//! macOS updater configuration, packaging settings, signing keychain, cache policy, and notarization journaling.

use super::{common::*, packaging::*};
use dsh_prelude::{
    anyhow::{anyhow, bail},
    serde::{Deserialize, Serialize},
    serde_json::{self, Value},
};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub const MACOS_APP_UPDATE_CONFIG_FILENAME: &str = "app-update.yml";

fn non_empty_string<'a>(value: Option<&'a str>, label: &str) -> Result<&'a str> {
    match value {
        Some(value) if !value.is_empty() => Ok(value),
        _ => bail!("desktop macOS update config: {label} must be a non-empty string"),
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct MacOSAppUpdateFeed {
    #[serde(rename = "publicUrl")]
    pub public_url: String,
    pub channel: UpdateChannel,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct MacOSAppUpdateConfig {
    pub provider: String,
    pub url: String,
    pub channel: UpdateChannel,
    #[serde(rename = "updaterCacheDirName")]
    pub updater_cache_dir_name: String,
}

pub fn resolve_macos_app_update_feed(publish: &Value) -> Result<MacOSAppUpdateFeed> {
    let Some(providers) = publish.as_array().filter(|providers| providers.len() == 1) else {
        bail!("desktop macOS update config: publish must contain exactly one provider");
    };
    let provider = providers[0].as_object().ok_or_else(|| {
        anyhow!("desktop macOS update config: publish provider must be an object")
    })?;
    let channel = provider
        .get("channel")
        .and_then(Value::as_str)
        .unwrap_or("");
    if provider.get("provider").and_then(Value::as_str) != Some("generic")
        || !matches!(channel, "nightly" | "stable")
    {
        bail!(
            "desktop macOS update config: publish provider must be generic with nightly or stable channel"
        );
    }
    let public_url = non_empty_string(
        provider.get("url").and_then(Value::as_str),
        "publish provider URL",
    )?;
    Ok(MacOSAppUpdateFeed {
        public_url: public_url.to_owned(),
        channel: if channel == "stable" {
            UpdateChannel::Stable
        } else {
            UpdateChannel::Nightly
        },
    })
}

pub fn create_macos_app_update_config(
    update: &MacOSAppUpdateFeed,
    updater_cache_dir_name: &str,
) -> Result<MacOSAppUpdateConfig> {
    Ok(MacOSAppUpdateConfig {
        provider: "generic".to_owned(),
        url: non_empty_string(Some(&update.public_url), "public URL")?.to_owned(),
        channel: update.channel,
        updater_cache_dir_name: non_empty_string(
            Some(updater_cache_dir_name),
            "updater cache directory",
        )?
        .to_owned(),
    })
}

fn update_yaml(config: &MacOSAppUpdateConfig) -> String {
    format!(
        "provider: {}\nurl: {}\nchannel: {}\nupdaterCacheDirName: {}\n",
        yaml_quote(&config.provider),
        yaml_quote(&config.url),
        config.channel.as_str(),
        yaml_quote(&config.updater_cache_dir_name)
    )
}

pub async fn write_macos_app_update_config(
    resources_dir: impl AsRef<Path>,
    update: &MacOSAppUpdateFeed,
    updater_cache_dir_name: &str,
) -> Result<()> {
    let config = create_macos_app_update_config(update, updater_cache_dir_name)?;
    dsh_prelude::tokio::fs::write(
        resources_dir
            .as_ref()
            .join(MACOS_APP_UPDATE_CONFIG_FILENAME),
        update_yaml(&config),
    )
    .await?;
    Ok(())
}

pub async fn verify_macos_app_update_config(
    app_path: impl AsRef<Path>,
    update: &MacOSAppUpdateFeed,
    updater_cache_dir_name: Option<&str>,
) -> Result<()> {
    let path = app_path
        .as_ref()
        .join("Contents/Resources")
        .join(MACOS_APP_UPDATE_CONFIG_FILENAME);
    let text = dsh_prelude::tokio::fs::read_to_string(&path)
        .await
        .map_err(|error| {
            anyhow!(
                "desktop macOS update config: cannot read {}: {error}",
                path.display()
            )
        })?;
    let values = yaml_top_level(&text);
    let get = |key: &str| values.get(key).and_then(Value::as_str).unwrap_or("");
    if get("provider") != "generic"
        || get("url") != update.public_url
        || get("channel") != update.channel.as_str()
    {
        bail!(
            "desktop macOS update config: {} does not match {}",
            path.display(),
            update.public_url
        );
    }
    let actual_cache = non_empty_string(
        Some(get("updaterCacheDirName")),
        "app-update.yml.updaterCacheDirName",
    )?;
    if let Some(expected) = updater_cache_dir_name {
        if actual_cache != expected {
            bail!(
                "desktop macOS update config: {} has updater cache directory {actual_cache}; expected {expected}",
                path.display()
            );
        }
    }
    Ok(())
}

fn proxy(environment: &Environment, name: &str, protocols: &[&str]) -> Result<Option<String>> {
    let Some(value) = environment
        .get(name)
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
    else {
        return Ok(None);
    };
    let parsed = url::Url::parse(value)
        .map_err(|_| anyhow!("desktop package: {name} must be a proxy URL"))?;
    if !protocols.contains(&parsed.scheme())
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.path() != "/"
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        bail!(
            "desktop package: {name} requires an unauthenticated {} proxy origin",
            protocols.join("/")
        );
    }
    Ok(Some(parsed.origin().ascii_serialization()))
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct MacOSPackageSettings {
    #[serde(rename = "packConcurrency")]
    pub pack_concurrency: u32,
    #[serde(rename = "zipCompressionLevel")]
    pub zip_compression_level: u32,
    #[serde(rename = "downloadProxy", skip_serializing_if = "Option::is_none")]
    pub download_proxy: Option<String>,
    #[serde(rename = "notarizationProxy", skip_serializing_if = "Option::is_none")]
    pub notarization_proxy: Option<String>,
}

pub fn resolve_macos_package_settings(environment: &Environment) -> Result<MacOSPackageSettings> {
    let concurrency = environment
        .get("DSH_DESKTOP_MACOS_PACK_CONCURRENCY")
        .map(String::as_str)
        .unwrap_or("4");
    if concurrency.is_empty()
        || concurrency.starts_with('0')
        || !concurrency.bytes().all(|byte| byte.is_ascii_digit())
        || concurrency.parse::<u32>().is_err()
    {
        bail!("desktop package: DSH_DESKTOP_MACOS_PACK_CONCURRENCY must be a positive integer");
    }
    let compression = environment
        .get("DSH_DESKTOP_MACOS_ZIP_COMPRESSION_LEVEL")
        .map(String::as_str)
        .unwrap_or("3");
    if compression.len() != 1 || !compression.bytes().all(|byte| byte.is_ascii_digit()) {
        bail!(
            "desktop package: DSH_DESKTOP_MACOS_ZIP_COMPRESSION_LEVEL must be an integer from 0 to 9"
        );
    }
    Ok(MacOSPackageSettings {
        zip_compression_level: compression.parse()?,
        pack_concurrency: concurrency.parse()?,
        download_proxy: proxy(
            environment,
            "DSH_DESKTOP_MACOS_DOWNLOAD_PROXY",
            &["http", "https"],
        )?,
        notarization_proxy: proxy(
            environment,
            "DSH_DESKTOP_MACOS_NOTARIZATION_PROXY",
            &["http"],
        )?,
    })
}

pub fn macos_download_environment(
    environment: &Environment,
    proxy_url: Option<&str>,
) -> Environment {
    let Some(proxy_url) = proxy_url else {
        return environment.clone();
    };
    let mut output: Environment = environment
        .iter()
        .filter(|(name, _)| {
            let lower = name.to_ascii_lowercase();
            !(matches!(
                lower.as_str(),
                "http_proxy"
                    | "https_proxy"
                    | "all_proxy"
                    | "no_proxy"
                    | "npm_config_http_proxy"
                    | "npm_config_https_proxy"
                    | "npm_config_proxy"
                    | "npm_config_noproxy"
            ) || name.eq_ignore_ascii_case("ELECTRON_GET_USE_PROXY"))
        })
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    for name in ["HTTP_PROXY", "HTTPS_PROXY", "http_proxy", "https_proxy"] {
        output.insert(name.to_owned(), proxy_url.to_owned());
    }
    output.insert("NO_PROXY".to_owned(), "localhost,127.0.0.1,::1".to_owned());
    output.insert("no_proxy".to_owned(), "localhost,127.0.0.1,::1".to_owned());
    output.insert("ELECTRON_GET_USE_PROXY".to_owned(), "1".to_owned());
    output
}

pub fn validate_macos_signature_cache_directory(path: impl AsRef<Path>) -> Result<PathBuf> {
    let path = path.as_ref();
    if path.as_os_str().is_empty()
        || path.as_os_str().to_string_lossy().contains('\0')
        || !path.is_absolute()
    {
        bail!("DSH_DESKTOP_MACOS_SIGNATURE_CACHE_DIR must be a nonempty absolute directory");
    }
    let root = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let mut ancestor = root.clone();
    loop {
        let info = fs::symlink_metadata(&ancestor).map_err(|_| {
            anyhow!(
                "macOS signature cache: expected an unlinked directory: {}",
                ancestor.display()
            )
        })?;
        if !info.is_dir() || info.file_type().is_symlink() {
            bail!(
                "macOS signature cache: expected an unlinked directory: {}",
                ancestor.display()
            );
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if ancestor == root
                && (info.uid() != libc_getuid()
                    || info.mode() & 0o077 != 0
                    || info.mode() & 0o700 != 0o700)
            {
                bail!(
                    "macOS signature cache: directory must be private, accessible and owned by the current account: {}",
                    root.display()
                );
            }
        }
        if ancestor.parent().is_none_or(|parent| parent == ancestor) {
            break;
        }
        ancestor = ancestor.parent().unwrap().to_path_buf();
    }
    if fs::metadata(&root).is_err() {
        bail!(
            "macOS signature cache: expected an unlinked directory: {}",
            root.display()
        );
    }
    Ok(root)
}

#[cfg(unix)]
fn libc_getuid() -> u32 {
    // Avoid a libc dependency in this crate: the ownership check is only reached on
    // Unix, and `/usr/bin/id -u` is part of the platform baseline used by packaging.
    command_stdout("/usr/bin/id", &["-u"], None)
        .ok()
        .and_then(|value| value.trim().parse().ok())
        .unwrap_or(u32::MAX)
}
#[cfg(not(unix))]
fn libc_getuid() -> u32 {
    u32::MAX
}

pub fn resolve_macos_signature_cache_directory(
    environment: &Environment,
    target_build_root: impl AsRef<Path>,
) -> Result<PathBuf> {
    match environment.get("DSH_DESKTOP_MACOS_SIGNATURE_CACHE_DIR") {
        Some(selected) => validate_macos_signature_cache_directory(selected),
        None => Ok(target_build_root.as_ref().join("signature-cache")),
    }
}

pub fn execute_apple(command: &str, args: &[&str]) -> Result<String> {
    match command_stdout(command, args, None) {
        Ok(output) => Ok(output),
        Err(_) => bail!(
            "desktop macOS signing: {command} {} failed; check certificate, password, and signing access",
            args.first().copied().unwrap_or("")
        ),
    }
}

pub fn read_user_keychains(run: &dyn Fn(&str, &[&str]) -> Result<String>) -> Result<Vec<String>> {
    let output = run("/usr/bin/security", &["list-keychains", "-d", "user"])?;
    Ok(output
        .lines()
        .map(|line| line.trim().trim_matches('"').to_owned())
        .filter(|path| !path.is_empty())
        .collect())
}

pub async fn with_macos_signing_keychain<F, Fut>(
    environment: &Environment,
    action: F,
    run: &dyn Fn(&str, &[&str]) -> Result<String>,
) -> Result<()>
where
    F: FnOnce(Environment) -> Fut,
    Fut: std::future::Future<Output = Result<()>>,
{
    let certificate = environment
        .get("CSC_LINK")
        .filter(|value| !value.is_empty());
    let export_password = environment.get("CSC_KEY_PASSWORD");
    let (Some(certificate), Some(export_password)) = (certificate, export_password) else {
        bail!("desktop macOS signing: CSC_LINK and CSC_KEY_PASSWORD are required");
    };
    let directory = std::env::temp_dir().join(format!(
        "dsh-macos-signing-{}",
        dsh_prelude::uuid::Uuid::new_v4()
    ));
    fs::create_dir(&directory)?;
    let keychain = directory.join("signing.keychain-db");
    let password = format!(
        "{}-{}",
        dsh_prelude::uuid::Uuid::new_v4().simple(),
        dsh_prelude::uuid::Uuid::new_v4().simple()
    );
    let security = |args: &[&str]| run("/usr/bin/security", args);
    let mut created = false;
    let mut previous_keychains = None;
    let result = async {
        security(&[
            "create-keychain",
            "-p",
            &password,
            &keychain.to_string_lossy(),
        ])?;
        created = true;
        security(&[
            "unlock-keychain",
            "-p",
            &password,
            &keychain.to_string_lossy(),
        ])?;
        security(&["set-keychain-settings", &keychain.to_string_lossy()])?;
        security(&[
            "import",
            certificate,
            "-k",
            &keychain.to_string_lossy(),
            "-P",
            export_password,
            "-T",
            "/usr/bin/codesign",
            "-T",
            "/usr/bin/productbuild",
        ])?;
        security(&[
            "set-key-partition-list",
            "-S",
            "apple-tool:,apple:",
            "-s",
            "-k",
            &password,
            &keychain.to_string_lossy(),
        ])?;
        let previous = read_user_keychains(run)?;
        let keychain_name = keychain.to_string_lossy().into_owned();
        let mut args = vec!["list-keychains", "-d", "user", "-s", keychain_name.as_str()];
        args.extend(previous.iter().map(String::as_str));
        security(&args)?;
        previous_keychains = Some(previous);
        let probe = directory.join("probe");
        run("/bin/cp", &["/usr/bin/true", &probe.to_string_lossy()])?;
        let identity = format!(
            "Developer ID Application: {}",
            environment
                .get("DSH_DESKTOP_MACOS_SIGNING_IDENTITY")
                .map(String::as_str)
                .unwrap_or("")
        );
        run(
            "/usr/bin/codesign",
            &[
                "--force",
                "--sign",
                &identity,
                "--keychain",
                &keychain.to_string_lossy(),
                "--timestamp",
                "--options",
                "runtime",
                &probe.to_string_lossy(),
            ],
        )?;
        run(
            "/usr/bin/codesign",
            &["--verify", "--strict", &probe.to_string_lossy()],
        )?;
        let mut child = environment.clone();
        child.insert(
            "CSC_KEYCHAIN".to_owned(),
            keychain.to_string_lossy().into_owned(),
        );
        child.insert(
            "DSH_DESKTOP_MACOS_SIGNING_PROBE".to_owned(),
            probe.to_string_lossy().into_owned(),
        );
        child.remove("CSC_LINK");
        child.remove("CSC_KEY_PASSWORD");
        action(child).await
    }
    .await;
    let cleanup = (|| -> Result<()> {
        if let Some(previous) = previous_keychains {
            let mut args = vec!["list-keychains", "-d", "user", "-s"];
            args.extend(previous.iter().map(String::as_str));
            security(&args)?;
        }
        if created {
            security(&["delete-keychain", &keychain.to_string_lossy()])?;
        }
        Ok(())
    })();
    let _ = fs::remove_dir_all(&directory);
    cleanup?;
    result
}

const NOTARY_AUTH_FLAGS: &[&str] = &[
    "--apple-id",
    "--password",
    "--team-id",
    "--key",
    "--key-id",
    "--issuer",
    "--keychain",
    "--keychain-profile",
];

pub fn notary_credentials(args: &[String]) -> Vec<String> {
    args.iter()
        .enumerate()
        .filter(|(index, _)| *index > 0 && NOTARY_AUTH_FLAGS.contains(&args[index - 1].as_str()))
        .map(|(_, value)| value.clone())
        .collect()
}

pub async fn execute_notarytool(args: &[String]) -> Result<String> {
    let argv: Vec<&str> = std::iter::once("notarytool")
        .chain(args.iter().map(String::as_str))
        .collect();
    let output = command_output("/usr/bin/xcrun", &argv, None)?;
    if output.status.success()
        || (args.first().is_some_and(|arg| arg == "wait") && !output.stdout.is_empty())
    {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    bail!(
        "notarytool {} failed (code: {}, signal: none)\nstdout: {}\nstderr: {}",
        args.first().map(String::as_str).unwrap_or(""),
        output
            .status
            .code()
            .map_or("unknown".to_owned(), |code| code.to_string()),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

pub async fn run_logged_notarytool(
    args: &[String],
    directory: Option<&Path>,
    invoke: &(
         dyn for<'a> Fn(&'a [String]) -> dsh_prelude::futures::future::BoxFuture<'a, Result<String>>
             + Send
             + Sync
     ),
) -> Result<String> {
    let credentials = notary_credentials(args);
    if args.first().map(String::as_str) != Some("submit") || !args.iter().any(|arg| arg == "--wait")
    {
        return packaging_step(
            directory,
            &format!(
                "notarytool:{}",
                args.first().map(String::as_str).unwrap_or("")
            ),
            || async {
                let output = invoke(args).await?;
                if let Some(directory) = directory {
                    if args.first().map(String::as_str) == Some("log") {
                        record_packaging_event(
                            directory,
                            serde_json::json!({
                                "type":"notary-diagnostics",
                                "submissionId":args.get(1),
                                "text":redact(&output,&credentials),
                            }),
                        )?;
                    }
                }
                Ok(output)
            },
            &credentials,
        )
        .await;
    }
    let artifact = Path::new(
        args.get(1)
            .ok_or_else(|| anyhow!("desktop notarization: missing artifact"))?,
    )
    .file_name()
    .map(|name| name.to_string_lossy().into_owned())
    .unwrap_or_default();
    let upload_args: Vec<String> = args
        .iter()
        .filter(|arg| arg.as_str() != "--wait")
        .cloned()
        .chain(["--no-wait".to_owned()])
        .collect();
    let uploaded = packaging_step(
        directory,
        &format!("notarytool:upload:{artifact}"),
        || async { invoke(&upload_args).await },
        &credentials,
    )
    .await?;
    let submission: Value = serde_json::from_str(&uploaded)?;
    let submission_id = submission.get("id").and_then(Value::as_str).unwrap_or("");
    let valid_id = submission_id.len() == 36
        && submission_id
            .bytes()
            .enumerate()
            .all(|(index, byte)| match index {
                8 | 13 | 18 | 23 => byte == b'-',
                _ => byte.is_ascii_hexdigit(),
            });
    if !valid_id {
        bail!("desktop notarization: submit returned no valid submission ID");
    }
    if let Some(directory) = directory {
        record_packaging_event(
            directory,
            serde_json::json!({"type":"notary-submission","artifact":artifact,"submissionId":submission_id}),
        )?;
    }
    let mut authorization = Vec::new();
    for (index, arg) in args.iter().enumerate() {
        if NOTARY_AUTH_FLAGS.contains(&arg.as_str()) {
            if let Some(value) = args.get(index + 1) {
                authorization.push(arg.clone());
                authorization.push(value.clone());
            }
        }
    }
    let wait_args: Vec<String> = ["wait".to_owned(), submission_id.to_owned()]
        .into_iter()
        .chain(authorization)
        .chain(["--output-format".to_owned(), "json".to_owned()])
        .collect();
    let mut rejected_output = None;
    let wait = packaging_step(
        directory,
        &format!("notarytool:wait:{artifact}"),
        || async {
            let output = invoke(&wait_args).await?;
            let result: Value = serde_json::from_str(&output)?;
            if let Some(directory) = directory {
                record_packaging_event(
                    directory,
                    serde_json::json!({
                        "type":"notary-result","artifact":artifact,"submissionId":submission_id,
                        "status":result.get("status").and_then(Value::as_str),
                    }),
                )?;
            }
            if result.get("id").and_then(Value::as_str) != Some(submission_id) {
                bail!("desktop notarization: wait returned a different submission ID");
            }
            if result.get("status").and_then(Value::as_str) != Some("Accepted") {
                rejected_output = Some(output.clone());
                bail!("desktop notarization: Apple did not accept the submission");
            }
            Ok(output)
        },
        &credentials,
    )
    .await;
    match wait {
        Err(error)
            if error.to_string() == "desktop notarization: Apple did not accept the submission" =>
        {
            if let Some(output) = rejected_output {
                return Ok(output);
            }
            Err(error)
        }
        other => other,
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct MacOSSigningEnvironment {
    #[serde(rename = "signingIdentity")]
    pub signing_identity: String,
    #[serde(rename = "teamId")]
    pub team_id: String,
}

fn apple_capture(command: &str, args: &[&str], input: Option<&str>) -> Result<(String, String)> {
    let mut process = std::process::Command::new(command);
    process
        .args(args)
        .stdin(if input.is_some() {
            std::process::Stdio::piped()
        } else {
            std::process::Stdio::null()
        })
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = process.spawn()?;
    if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
        use std::io::Write;
        stdin.write_all(input.as_bytes())?;
    }
    let output = child.wait_with_output()?;
    if !output.status.success() {
        bail!("macOS signature cache: {command} verification failed");
    }
    Ok((
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    ))
}

pub fn macos_plist(xml: &str) -> Result<Value> {
    if xml.trim().is_empty() {
        return Ok(Value::Object(Default::default()));
    }
    let (stdout, _) = apple_capture(
        "/usr/bin/plutil",
        &["-convert", "json", "-o", "-", "-"],
        Some(xml),
    )?;
    Ok(serde_json::from_str(&stdout)?)
}

#[derive(Clone, Debug)]
pub struct MacOSSignatureInspection {
    pub certificate: String,
    pub details: String,
    pub entitlements: Value,
}

pub fn inspect_macos_signature(path: impl AsRef<Path>) -> Result<MacOSSignatureInspection> {
    let directory = std::env::temp_dir().join(format!(
        "dsh-signature-policy-{}",
        dsh_prelude::uuid::Uuid::new_v4()
    ));
    fs::create_dir(&directory)?;
    let result = (|| {
        let prefix = directory.join("certificate");
        let prefix_text = prefix.to_string_lossy().into_owned();
        let extract = format!("--extract-certificates={prefix_text}");
        let (stdout, stderr) = apple_capture(
            "/usr/bin/codesign",
            &[
                "--display",
                "--verbose=4",
                &extract,
                "--entitlements",
                "-",
                "--xml",
                &path.as_ref().to_string_lossy(),
            ],
            None,
        )?;
        let certificate = sha256_hex(&fs::read(directory.join("certificate0"))?);
        Ok(MacOSSignatureInspection {
            certificate,
            details: stderr,
            entitlements: macos_plist(&stdout)?,
        })
    })();
    let _ = fs::remove_dir_all(directory);
    result
}

pub fn assert_macos_signature_details(
    details: &str,
    expected: &MacOSSigningEnvironment,
) -> Result<()> {
    let fields: std::collections::HashSet<_> = details.lines().map(str::trim).collect();
    let authority = format!(
        "Authority=Developer ID Application: {}",
        expected.signing_identity
    );
    let team = format!("TeamIdentifier={}", expected.team_id);
    let mut missing = Vec::new();
    if !fields.contains(authority.as_str()) {
        missing.push(authority);
    }
    if !fields.contains(team.as_str()) {
        missing.push(team);
    }
    if !missing.is_empty() {
        bail!(
            "desktop macOS signing: signature does not match the release identity; missing {}",
            missing.join(", ")
        );
    }
    Ok(())
}

pub fn assert_macos_runtime_signature_details(
    details: &str,
    expected: &MacOSSigningEnvironment,
) -> Result<()> {
    assert_macos_signature_details(details, expected)?;
    let fields: Vec<_> = details.lines().map(str::trim).collect();
    if !fields
        .iter()
        .any(|line| line.starts_with("Timestamp=") && line.len() > "Timestamp=".len())
    {
        bail!("desktop macOS signing: runtime signature has no secure timestamp");
    }
    if !fields.iter().any(|line| {
        let Some(index) = line.find("flags=0x") else {
            return false;
        };
        let rest = &line[index + 8..];
        let digits: String = rest
            .chars()
            .take_while(|character| character.is_ascii_hexdigit())
            .collect();
        !digits.is_empty()
            && rest[digits.len()..].starts_with("(runtime)")
            && rest[digits.len() + 9..]
                .chars()
                .next()
                .is_none_or(|character| character.is_whitespace())
    }) {
        bail!("desktop macOS signing: runtime signature does not enable hardened runtime");
    }
    Ok(())
}

pub async fn sign_macos_runtime_code(
    path: impl AsRef<Path>,
    identifier: &str,
    expected: &MacOSSigningEnvironment,
    entitlements: Option<&Path>,
) -> Result<()> {
    let keychain = std::env::var("CSC_KEYCHAIN").ok().filter(|value| !value.is_empty())
        .ok_or_else(|| anyhow!("desktop macOS signing: run through the package command to prepare the signing keychain"))?;
    let mut args = vec![
        "--force".to_owned(),
        "--sign".to_owned(),
        expected.signing_identity.clone(),
        "--keychain".to_owned(),
        keychain,
        "--identifier".to_owned(),
        identifier.to_owned(),
        "--timestamp".to_owned(),
        "--options".to_owned(),
        "runtime".to_owned(),
    ];
    if let Some(entitlements) = entitlements {
        args.push("--entitlements".to_owned());
        args.push(entitlements.to_string_lossy().into_owned());
    }
    args.push(path.as_ref().to_string_lossy().into_owned());
    let output = dsh_prelude::tokio::process::Command::new("/usr/bin/codesign")
        .args(&args)
        .output()
        .await?;
    if !output.status.success() {
        bail!(
            "desktop macOS signing: codesign exited with {}",
            output.status.code().unwrap_or(-1)
        );
    }
    Ok(())
}

#[derive(Clone)]
pub struct MacOSCachedSigner {
    pub policy: String,
    pub identifier: String,
    pub expected: MacOSSigningEnvironment,
    pub certificate: String,
    pub entitlements: Option<PathBuf>,
    pub desired_entitlements: Value,
}

impl MacOSCachedSigner {
    pub async fn sign(&self, path: impl AsRef<Path>) -> Result<()> {
        sign_macos_runtime_code(
            path,
            &self.identifier,
            &self.expected,
            self.entitlements.as_deref(),
        )
        .await
    }

    pub fn verify(&self, path: impl AsRef<Path>) -> Result<()> {
        let bytes = fs::read(path.as_ref())?;
        if bytes.len() < 4
            || !matches!(
                &bytes[..4],
                [0xce, 0xfa, 0xed, 0xfe]
                    | [0xcf, 0xfa, 0xed, 0xfe]
                    | [0xfe, 0xed, 0xfa, 0xce]
                    | [0xfe, 0xed, 0xfa, 0xcf]
            )
        {
            bail!("macOS signature cache: only thin Mach-O files can be reused");
        }
        apple_capture(
            "/usr/bin/codesign",
            &[
                "--verify",
                "--strict",
                "--verbose=2",
                &path.as_ref().to_string_lossy(),
            ],
            None,
        )?;
        let actual = inspect_macos_signature(path)?;
        assert_macos_runtime_signature_details(&actual.details, &self.expected)?;
        if actual.certificate != self.certificate
            || !actual
                .details
                .lines()
                .any(|line| line == format!("Identifier={}", self.identifier))
            || actual.entitlements != self.desired_entitlements
        {
            bail!(
                "macOS signature cache: signature does not match certificate, identifier, or entitlements"
            );
        }
        Ok(())
    }
}

fn file_digest_or_empty(path: impl AsRef<Path>) -> Result<String> {
    match fs::read(path.as_ref()) {
        Ok(bytes) => Ok(sha256_hex(&bytes)),
        Err(_) => Ok(sha256_hex(&[])),
    }
}

pub fn macos_cache_policy(
    probe: impl AsRef<Path>,
) -> Result<impl Fn(&str, MacOSSigningEnvironment, Option<PathBuf>) -> Result<MacOSCachedSigner>> {
    let certificate = inspect_macos_signature(probe)?.certificate;
    let release = command_stdout("/usr/bin/uname", &["-r"], None)
        .unwrap_or_default()
        .trim()
        .to_owned();
    let tools = vec![
        file_digest_or_empty("/usr/bin/codesign")?,
        file_digest_or_empty("verify-macos-signature.mjs")?,
        file_digest_or_empty("macos-cache-policy.ts")?,
        file_digest_or_empty("macos-signature-cache.ts")?,
    ];
    Ok(
        move |identifier: &str,
              expected: MacOSSigningEnvironment,
              entitlements: Option<PathBuf>| {
            let entitlement_bytes = entitlements.as_ref().map(fs::read).transpose()?;
            let desired = match (&entitlements, &entitlement_bytes) {
                (Some(_), Some(bytes)) => macos_plist(&String::from_utf8_lossy(bytes))?,
                _ => Value::Object(Default::default()),
            };
            let policy = serde_json::to_string(&serde_json::json!({
                "certificate": certificate,
                "identifier": identifier,
                "expected": expected,
                "entitlements": entitlement_bytes.as_ref().map(|bytes| base64_encode(bytes)),
                "tools": tools,
                "os": release,
            }))?;
            Ok(MacOSCachedSigner {
                policy,
                identifier: identifier.to_owned(),
                expected,
                certificate: certificate.clone(),
                entitlements,
                desired_entitlements: desired,
            })
        },
    )
}
