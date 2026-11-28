//! Electron-builder configuration construction and installer locale resources.
//!
//! The JavaScript oracle embeds executable closures in the returned object.
//! Rust cannot serialize those closures into JSON; this module returns the exact
//! static configuration and a typed hook manifest that the native packaging
//! adapter must implement with the same ordering and failure behavior.

use super::support::{
    Environment, Result, desktop_artifact_output, desktop_target_build_paths,
    resolve_desktop_app_id, resolve_desktop_auto_update_config, resolve_desktop_build_commit,
    resolve_desktop_build_target, resolve_desktop_build_version,
    resolve_desktop_policy_environment, resolve_macos_notarization_environment,
    resolve_macos_signing_environment,
};
use super::windows_sign::{
    resolve_certificate_file, resolve_sign_tool, resolve_token_identity,
    resolve_windows_update_publisher,
};
use dsh_prelude::serde_json::{Map, Value, json};
use dsh_prelude::{
    chrono::Datelike,
    serde::{Deserialize, Serialize},
};
use regex::Regex;
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct InstallerLocale {
    pub id: String,
    #[serde(rename = "nsisLanguage")]
    pub nsis_language: String,
    pub strings: Map<String, Value>,
    pub uninstaller: Map<String, Value>,
}

fn dictionary(name: &str, value: Option<&Value>, key: &str) -> Result<Map<String, Value>> {
    let Some(object) = value.and_then(Value::as_object) else {
        return Err(format!("{name}: expected text dictionary"));
    };
    for (key, text) in object {
        if text.as_str().is_none_or(str::is_empty) {
            return Err(format!("{name}: {key} must be nonempty text"));
        }
        if text
            .as_str()
            .is_some_and(|text| text.contains('\u{200b}') || text.contains('\u{feff}'))
        {
            return Err(format!(
                "{name}: {key} contains an invisible locale character"
            ));
        }
    }
    let _ = key;
    Ok(object.clone())
}

fn placeholders(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut found = Vec::new();
    for index in 0..chars.len() {
        if chars[index] == '%' {
            let mut end = index + 1;
            if end < chars.len() {
                end += 1;
            }
            found.push(chars[index..end].iter().collect::<String>());
        } else if chars[index] == '/'
            && (index == 0
                || !(chars[index - 1].is_ascii_alphanumeric() || chars[index - 1] == '/'))
        {
            let mut end = index + 1;
            while end < chars.len() && (chars[end].is_ascii_uppercase() || chars[end] == '_') {
                end += 1;
            }
            if end > index + 1 {
                if end < chars.len() && chars[end] == '=' {
                    end += 1;
                    while end < chars.len()
                        && (chars[end].is_ascii_alphanumeric() || matches!(chars[end], '-' | '_'))
                    {
                        end += 1;
                    }
                }
                found.push(chars[index..end].iter().collect::<String>());
            }
        }
    }
    found.join(",")
}

/// Read and validate installer translations before generating compiler input.
pub fn read_installer_locales(directory: impl AsRef<Path>) -> Result<Vec<InstallerLocale>> {
    let directory = directory.as_ref();
    let mut names = Vec::new();
    for entry in fs::read_dir(directory)
        .map_err(|error| format!("installer locales: cannot read directory: {error}"))?
    {
        let entry =
            entry.map_err(|error| format!("installer locales: cannot read directory: {error}"))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".json") {
            names.push(name);
        }
    }
    names.sort_by(|left, right| {
        if left == "en_US.json" {
            std::cmp::Ordering::Less
        } else if right == "en_US.json" {
            std::cmp::Ordering::Greater
        } else {
            left.cmp(right)
        }
    });
    let filename_pattern = Regex::new(r"^[a-z]{2}_[A-Z]{2}\.json$").unwrap();
    let language_pattern = Regex::new(r"^[A-Z]+$").unwrap();
    let string_key_pattern = Regex::new(r"^INSTALLER_[A-Z_]+$").unwrap();
    let mut locales = Vec::new();
    for name in names {
        if !filename_pattern.is_match(&name) {
            return Err(format!("{name}: invalid installer language filename"));
        }
        let text = fs::read_to_string(directory.join(&name))
            .map_err(|error| format!("{name}: cannot read locale: {error}"))?;
        let resource: Value = dsh_prelude::serde_json::from_str(&text)
            .map_err(|_| format!("{name}: invalid locale JSON"))?;
        let Some(object) = resource.as_object() else {
            return Err(format!("{name}: invalid NSIS language identifier"));
        };
        let nsis_language = object
            .get("nsisLanguage")
            .and_then(Value::as_str)
            .unwrap_or("");
        if !language_pattern.is_match(nsis_language) {
            return Err(format!("{name}: invalid NSIS language identifier"));
        }
        let strings = dictionary(&name, object.get("strings"), "strings")?;
        if strings.keys().any(|key| !string_key_pattern.is_match(key)) {
            return Err(format!("{name}: invalid installer string key"));
        }
        let uninstaller = dictionary(&name, object.get("uninstaller"), "uninstaller")?;
        locales.push(InstallerLocale {
            id: name.strip_suffix(".json").unwrap_or(&name).to_string(),
            nsis_language: nsis_language.to_string(),
            strings,
            uninstaller,
        });
    }
    for id in [
        "en_US", "zh_CN", "ja_JP", "es_ES", "fr_FR", "de_DE", "ru_RU", "pt_BR",
    ] {
        if !locales.iter().any(|locale| locale.id == id) {
            return Err(format!("installer locales: missing {id}.json"));
        }
    }
    let Some(english) = locales.iter().find(|locale| locale.id == "en_US") else {
        return Err("installer locales: missing English strings".to_string());
    };
    if english.strings.is_empty() {
        return Err("installer locales: missing English strings".to_string());
    }
    let mut uninstaller_keys: Vec<_> = english.uninstaller.keys().cloned().collect();
    uninstaller_keys.sort();
    if uninstaller_keys.join(",") != "finished,welcome" {
        return Err(
            "installer locales: expected uninstaller welcome and finished text".to_string(),
        );
    }
    let mut languages = std::collections::HashSet::new();
    for locale in &locales {
        if !languages.insert(locale.nsis_language.clone()) {
            return Err(format!(
                "{}: duplicate NSIS language {}",
                locale.id, locale.nsis_language
            ));
        }
        for (field, expected, actual) in [
            ("strings", &english.strings, &locale.strings),
            ("uninstaller", &english.uninstaller, &locale.uninstaller),
        ] {
            let mut expected_keys: Vec<_> = expected.keys().cloned().collect();
            let mut actual_keys: Vec<_> = actual.keys().cloned().collect();
            expected_keys.sort();
            actual_keys.sort();
            if expected_keys.join(",") != actual_keys.join(",") {
                return Err(format!("{}: {field} keys differ from English", locale.id));
            }
            for key in expected_keys {
                let expected_text = expected[&key].as_str().unwrap_or("");
                let actual_text = actual[&key].as_str().unwrap_or("");
                if placeholders(expected_text) != placeholders(actual_text) {
                    return Err(format!(
                        "{}: {key} changes format placeholders or commands",
                        locale.id
                    ));
                }
            }
        }
    }
    Ok(locales)
}

fn escape_nsis(text: &str) -> String {
    let mut output = String::new();
    for character in text.chars() {
        match character {
            '$' => output.push_str("$$"),
            '"' => output.push_str("$\\\""),
            '\r' => output.push_str("$\\r"),
            '\n' => output.push_str("$\\n"),
            other => output.push(other),
        }
    }
    output
}

/// Generate guarded NSIS LangString declarations from validated JSON resources.
pub fn render_installer_strings(locales: &[InstallerLocale]) -> String {
    let mut output = "; Generated from installer/locales/*.json.\n".to_string();
    for locale in locales {
        output.push_str(&format!("!ifdef LANG_{}\n", locale.nsis_language));
        for (key, text) in &locale.strings {
            output.push_str(&format!(
                "LangString {key} ${{LANG_{}}} \"{}\"\n",
                locale.nsis_language,
                escape_nsis(text.as_str().unwrap_or(""))
            ));
        }
        output.push_str("!endif\n");
    }
    output
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ElectronBuilderHookManifest {
    pub windows_before_build_prepares_installer_ui: bool,
    pub windows_signer_installed: bool,
    pub before_pack_extends_office_asar_unpack: bool,
    pub after_pack_verifies_desktop_runtime: bool,
    pub after_sign_verifies_signatures: bool,
    pub artifact_build_completed_notarizes_dmg: bool,
}

#[derive(Clone, Debug)]
pub struct ElectronBuilderConfig {
    /// Static electron-builder configuration, with the same keys and values as
    /// the JavaScript object where JSON representation is meaningful.
    pub config: Value,
    /// Executable behavior that a native packaging adapter must attach in the
    /// same electron-builder hook positions as the oracle.
    pub hooks: ElectronBuilderHookManifest,
    pub windows_signing_requested: bool,
    pub build_version: String,
    pub prepared_runtime_version: Option<String>,
}

fn read_product_version(app_root: &Path) -> Result<String> {
    let text = fs::read_to_string(app_root.join("package.json")).map_err(|error| {
        format!("desktop package: cannot read product package manifest: {error}")
    })?;
    let value: Value = dsh_prelude::serde_json::from_str(&text).map_err(|error| {
        format!("desktop package: cannot parse product package manifest: {error}")
    })?;
    value
        .get("version")
        .and_then(Value::as_str)
        .filter(|version| !version.is_empty())
        .map(str::to_string)
        .ok_or_else(|| "desktop package: product package manifest has no version".to_string())
}

/// Create electron-builder configuration from one release environment. This
/// root-aware form is the production entry; the compatibility function below
/// uses the Rust crate directory as the app root.
pub fn create_electron_builder_config_with_root(
    env: &Environment,
    host_platform: &str,
    host_arch: &str,
    prepared_runtime: Option<PathBuf>,
    prepared_runtime_version: Option<String>,
    app_root: &Path,
) -> Result<ElectronBuilderConfig> {
    let app_id = resolve_desktop_app_id(env)?;
    let target_platform = env.get("DSH_DESKTOP_TARGET_PLATFORM").map(String::as_str);
    let resolved_platform = target_platform.unwrap_or(host_platform);
    let resolved_arch = env
        .get("DSH_DESKTOP_TARGET_ARCH")
        .map_or(host_arch, String::as_str);
    if let Some(value) = env.get("DSH_DESKTOP_UNSIGNED") {
        if value != "0" && value != "1" {
            return Err("desktop package: DSH_DESKTOP_UNSIGNED must be 0 or 1".to_string());
        }
    }
    let unsigned = env
        .get("DSH_DESKTOP_UNSIGNED")
        .is_some_and(|value| value == "1");
    if let Some(value) = env.get("DSH_DESKTOP_MACOS_SKIP_NOTARIZATION") {
        if value != "0" && value != "1" {
            return Err(
                "desktop package: DSH_DESKTOP_MACOS_SKIP_NOTARIZATION must be 0 or 1".to_string(),
            );
        }
    }
    let skip_notarization = env
        .get("DSH_DESKTOP_MACOS_SKIP_NOTARIZATION")
        .is_some_and(|value| value == "1");
    if skip_notarization && (unsigned || resolved_platform != "darwin") {
        return Err("Skipping notarization requires a signed macOS build".to_string());
    }
    let packages_macos = target_platform == Some("darwin")
        || (target_platform.is_none() && host_platform == "darwin");
    let packages_windows = resolved_platform == "win32";
    let policy = if packages_macos && unsigned {
        None
    } else {
        Some(resolve_desktop_policy_environment(env)?)
    };
    let macos_signing = if packages_macos && !unsigned {
        Some(resolve_macos_signing_environment(env)?)
    } else {
        None
    };
    if packages_macos && !unsigned && !skip_notarization {
        resolve_macos_notarization_environment(env)?;
    }
    let target = resolve_desktop_build_target(env, host_platform, host_arch)?;
    let mut build_paths = desktop_target_build_paths(target, env)?;
    let output = desktop_artifact_output(&build_paths, unsigned, skip_notarization);
    let windows_signer = packages_windows && !unsigned;
    let update = if unsigned {
        None
    } else {
        Some(resolve_desktop_auto_update_config(
            env,
            resolved_platform,
            resolved_arch,
        )?)
    };
    if let Some(prepared) = prepared_runtime {
        build_paths.dsh = prepared;
    }
    let product_version = read_product_version(app_root)?;
    let build_version = resolve_desktop_build_version(env, &product_version)?;
    let packaged = resolve_desktop_build_commit(env)?;
    let windows_publisher = if windows_signer {
        let certificate_file = env.get("DSH_DESKTOP_WINDOWS_CER_FILE").map(String::as_str);
        resolve_certificate_file(certificate_file)?;
        resolve_sign_tool(env.get("DSH_DESKTOP_WINDOWS_SIGNTOOL").map(String::as_str))?;
        let mut identity_input = Environment::new();
        if let Some(value) = env.get("DSH_DESKTOP_WINDOWS_TOKEN_PIN") {
            identity_input.insert("tokenPin".to_string(), value.clone());
        }
        if let Some(value) = env.get("DSH_DESKTOP_WINDOWS_KEY_CONTAINER") {
            identity_input.insert("keyContainer".to_string(), value.clone());
        }
        resolve_token_identity(&identity_input)?;
        Some(resolve_windows_update_publisher(certificate_file)?)
    } else {
        None
    };
    let installer_locales = read_installer_locales(app_root.join("installer").join("locales"))?;
    let installer_language_ids: Vec<&str> = installer_locales
        .iter()
        .map(|locale| locale.id.as_str())
        .collect();

    let mut extra_metadata = Map::new();
    extra_metadata.insert("dshDesktopAppId".into(), json!(app_id));
    extra_metadata.insert(
        "dshDesktopUpdateChannel".into(),
        json!(
            update
                .as_ref()
                .map_or("nightly", |update| update.channel.as_str())
        ),
    );
    if let Some(policy) = &policy {
        extra_metadata.insert("dshMandatoryUpdatePolicy".into(), policy.clone());
    }
    if build_version != product_version {
        extra_metadata.insert("version".into(), json!(build_version));
    }
    if let Some(packaged) = &packaged {
        extra_metadata.insert("dshBuildCommit".into(), json!(packaged.commit));
        extra_metadata.insert("dshBuildDirty".into(), json!(packaged.dirty));
    }

    let script_dir = app_root;
    let resource = |name: &str| {
        script_dir
            .join("resources")
            .join(name)
            .to_string_lossy()
            .into_owned()
    };
    let script = |name: &str| {
        script_dir
            .join("scripts")
            .join(name)
            .to_string_lossy()
            .into_owned()
    };
    let unpack = json!([
        "**/*.{node,dylib,dll,so,exe}",
        "**/*.so.*",
        "**/spawn-helper",
        "**/@vscode/ripgrep-*/bin/rg",
        format!(
            "**/node_modules/@deepseek-ai/libreoffice-kit-{resolved_platform}-{resolved_arch}/**/*"
        ),
        "**/node_modules/@deepseek-ai/dsh-cua-macos/native/bin/**/*",
    ]);
    let mut extra_resources = vec![
        json!({ "from": build_paths.runtime.to_string_lossy(), "to": "runtime" }),
        json!({ "from": resource("icon-windows.png"), "to": "icon.png" }),
    ];
    if packages_windows {
        extra_resources.push(json!({ "from": resource("tray-windows.ico"), "to": "tray.ico" }));
    }
    let copyright_year = dsh_prelude::chrono::Local::now().year();
    let artifact_name = format!(
        "deepseek-harness-${{version}}-${{os}}-${{arch}}{}.${{ext}}",
        output.suffix
    );
    let config = json!({
        "appId": app_id,
        "protocols": [{ "name": "DeepSeek Harness", "schemes": ["dsh"] }],
        "extraMetadata": extra_metadata,
        "productName": "DeepSeek Harness",
        "copyright": format!("Copyright © {copyright_year} ${{productName}}"),
        "artifactName": artifact_name,
        "directories": { "output": output.directory.to_string_lossy() },
        "asar": true,
        "electronDist": build_paths.electron.to_string_lossy(),
        "electronFuses": { "runAsNode": true },
        "files": [
            "lib/main.js",
            "lib/operation-report-worker.js",
            "lib/welcome/**/*",
            "lib/preload-app.cjs",
            "lib/preload-mandatory.cjs",
            "lib/preload-platform-account.cjs",
            "lib/preload-update-dialog.cjs",
            "lib/preload-welcome.cjs",
            "renderer/**/*",
            "package.json",
            "!node_modules/**/*.{js,cjs,mjs,ts,cts,mts,css}.map",
            "!node_modules/**/*.tsbuildinfo",
            { "from": build_paths.dsh.to_string_lossy(), "to": "dsh", "filter": ["**/*"] },
            { "from": build_paths.dsh.join("node_modules").to_string_lossy(), "to": "dsh/node_modules", "filter": ["**/*"] },
        ],
        "asarUnpack": unpack,
        "extraResources": extra_resources,
        "mac": {
            "icon": resource("icon-macos.png"),
            "category": "public.app-category.developer-tools",
            "extendInfo": {
                "CFBundleLocalizations": ["en", "zh_CN", "ja", "es", "fr", "de", "ru", "pt"],
                "NSMicrophoneUsageDescription": "DeepSeek Harness uses your microphone to transcribe speech into message drafts.",
            },
            "identity": if unsigned { Some("-".to_string()) } else { macos_signing.as_ref().map(|value| value.signing_identity.clone()) },
            "forceCodeSigning": !unsigned,
            "hardenedRuntime": true,
            "entitlements": script("macos-entitlements.plist"),
            "entitlementsInherit": script("macos-entitlements.plist"),
            "signIgnore": ["/Contents/Resources/app\\.asar\\.unpacked/dsh(?:/|$)", "/Contents/Resources/runtime/primary-runtime(?:/|$)", "\\.pak$"],
            "notarize": !unsigned && !skip_notarization,
            "target": if unsigned { json!(["dmg"]) } else { json!(["dmg", "zip"]) },
        },
        "dmg": { "format": "ULMO", "sign": !unsigned, "writeUpdateInfo": false },
        "win": {
            "icon": resource("icon-windows.png"),
            "forceCodeSigning": !unsigned,
            "signtoolOptions": {
                "publisherName": windows_publisher.map_or(Value::Null, Value::String),
                "signingHashAlgorithms": ["sha256"],
            },
            "target": ["nsis"],
        },
        "linux": { "category": "Development", "target": ["AppImage"] },
        "nsis": {
            "uninstallDisplayName": "${productName}",
            "installerSidebar": build_paths.root.join("installer-ui/uninstaller-sidebar.bmp").to_string_lossy(),
            "uninstallerSidebar": build_paths.root.join("installer-ui/uninstaller-sidebar.bmp").to_string_lossy(),
            "include": script("installer.nsh"),
            "oneClick": false,
            "perMachine": false,
            "allowElevation": false,
            "allowToChangeInstallationDirectory": false,
            "installerLanguages": installer_language_ids,
            "differentialPackage": true,
        },
        "detectUpdateChannel": false,
        "publish": update.as_ref().map_or(Value::Null, |update| json!([{ "provider": "generic", "url": update.public_url, "channel": update.channel.as_str() }])),
    });
    Ok(ElectronBuilderConfig {
        config,
        hooks: ElectronBuilderHookManifest {
            windows_before_build_prepares_installer_ui: packages_windows,
            windows_signer_installed: windows_signer,
            before_pack_extends_office_asar_unpack: true,
            after_pack_verifies_desktop_runtime: true,
            after_sign_verifies_signatures: !unsigned,
            artifact_build_completed_notarizes_dmg: packages_macos && !unsigned,
        },
        windows_signing_requested: windows_signer,
        build_version,
        prepared_runtime_version,
    })
}

/// Compatibility signature matching the generated migration skeleton.
pub fn create_electron_builder_config(
    env: &Environment,
    host_platform: &str,
    host_arch: &str,
    prepared_runtime: Option<PathBuf>,
    prepared_runtime_version: Option<String>,
) -> Result<ElectronBuilderConfig> {
    create_electron_builder_config_with_root(
        env,
        host_platform,
        host_arch,
        prepared_runtime,
        prepared_runtime_version,
        Path::new(env!("CARGO_MANIFEST_DIR")),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nsis_escaping_matches_installer_contract() {
        assert_eq!(escape_nsis("a$\"b\nc"), "a$$$\\\"b$\\nc");
    }

    #[test]
    fn unsigned_flag_is_validated() {
        let env = Environment::from([
            ("DSH_DESKTOP_APP_ID".into(), "com.example.desktop".into()),
            ("DSH_DESKTOP_UNSIGNED".into(), "yes".into()),
        ]);
        let error =
            create_electron_builder_config(&env, "darwin", "arm64", None, None).unwrap_err();
        assert!(error.contains("DSH_DESKTOP_UNSIGNED"));
    }
}
