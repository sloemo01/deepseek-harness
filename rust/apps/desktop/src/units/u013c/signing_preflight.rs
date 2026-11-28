//! Production Windows signing preflight with one private never-executed probe.

use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};

use dsh_prelude::{
    anyhow::{Result, anyhow, bail, ensure},
    async_trait,
    serde_json::{Value, json},
    tokio::{process::Command, time::timeout},
};
use sha2::{Digest, Sha256};

use super::windows_timestamp::WindowsRuntimeSignature;

pub const PROBE_SOURCE: &str =
    "internal static class SigningProbe { private static int Main() { return 0; } }\n";
const WINDOWS_SIGNING_ENVIRONMENT_PREFIX: &str = "DSH_DESKTOP_WINDOWS_";

fn sensitive_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    upper.contains("KEY")
        || upper.contains("SECRET")
        || upper.contains("TOKEN")
        || upper.contains("PASSWORD")
}

/// Remove inherited credentials before starting a signing-related subprocess.
pub fn scrub_windows_signing_environment(
    environment: &HashMap<String, String>,
) -> HashMap<String, String> {
    environment
        .iter()
        .filter(|(name, _)| {
            !sensitive_name(name) && !name.starts_with(WINDOWS_SIGNING_ENVIRONMENT_PREFIX)
        })
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

/// Compile the isolated C# probe with a credential-free environment.
pub async fn compile_probe(
    compiler: &Path,
    source: &Path,
    output: &Path,
    environment: &HashMap<String, String>,
) -> Result<()> {
    let mut safe_environment = scrub_windows_signing_environment(environment);
    safe_environment.remove("NODE_OPTIONS");
    safe_environment.remove("NODE_PATH");
    let command = Command::new(compiler)
        .arg("/nologo")
        .arg("/target:exe")
        .arg("/platform:x64")
        .arg(format!("/out:{}", output.display()))
        .arg(source)
        .env_clear()
        .envs(&safe_environment)
        .output();
    let output_status = timeout(Duration::from_secs(30), command).await??;
    ensure!(
        output_status.status.success(),
        "Windows signing probe compiler failed with status {}",
        output_status.status
    );
    Ok(())
}

/// Certificate facts normally parsed from the configured public X.509 leaf.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SigningCertificateFacts {
    pub valid_from_unix_ms: i64,
    pub valid_to_unix_ms: i64,
    /// Uppercase hexadecimal thumbprint without colons.
    pub thumbprint: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenIdentityResult {
    Matched,
    ProviderUnavailable,
    ContainerUnavailable,
    CertificateMismatch,
    Unknown,
}

impl TokenIdentityResult {
    pub fn failure_message(self) -> &'static str {
        match self {
            Self::Matched => "Windows token identity matched",
            Self::ProviderUnavailable => {
                "Windows signing preflight requires the SafeNet token provider. No PIN was supplied."
            }
            Self::ContainerUnavailable => {
                "Windows signing preflight requires the configured key container. No PIN was supplied."
            }
            Self::CertificateMismatch => {
                "Windows signing preflight public certificate does not match the token container. No PIN was supplied."
            }
            Self::Unknown => {
                "Windows signing preflight could not verify the token identity. No PIN was supplied."
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SigningConfiguration {
    pub path: PathBuf,
    pub hash: String,
    pub is_nest: bool,
}

/// Narrow adapters around cross-lane signer, token, certificate, and audit owners.
/// Production integration supplies implementations backed by the corresponding
/// Windows signing units; tests can use deterministic fakes.
#[async_trait]
pub trait SigningPreflightAdapters: Send + Sync {
    async fn certificate_facts(&self, der_or_pem: &[u8]) -> Result<SigningCertificateFacts>;
    async fn inspect_identity(
        &self,
        certificate: &[u8],
        container: &str,
        environment: &HashMap<String, String>,
    ) -> Result<TokenIdentityResult>;
    async fn compile(
        &self,
        compiler: &Path,
        source: &Path,
        output: &Path,
        environment: &HashMap<String, String>,
    ) -> Result<()> {
        compile_probe(compiler, source, output, environment).await
    }
    async fn sign(&self, configuration: SigningConfiguration) -> Result<()>;
    async fn inspect(&self, path: &Path) -> Result<WindowsRuntimeSignature>;
    fn record(&self, event: Value) -> Result<()>;
    fn now_unix_ms(&self) -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |duration| duration.as_millis() as i64)
    }
}

/// Inputs to the preflight. Environment names exactly mirror the TypeScript script.
pub struct SigningPreflightOptions<'a> {
    pub run_directory: &'a Path,
    pub environment: &'a HashMap<String, String>,
    pub state_directory: Option<&'a Path>,
    pub adapters: &'a dyn SigningPreflightAdapters,
}

fn required_environment<'a>(
    environment: &'a HashMap<String, String>,
    name: &str,
) -> Result<&'a str> {
    environment
        .get(name)
        .map(String::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| anyhow!("Windows signing preflight requires {name}"))
}

fn sha256_file(path: &Path) -> Result<String> {
    Ok(hex::encode(Sha256::digest(fs::read(path)?)))
}

fn lstat_exists(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

/// Match public container keys before signing one never-executed probe and
/// verifying its certificate and timestamp. Static/interlock failures stop before compilation.
pub async fn preflight_windows_signing(options: SigningPreflightOptions<'_>) -> Result<()> {
    let environment = options.environment;
    let run_directory = options.run_directory;
    let adapters = options.adapters;
    let state = options
        .state_directory
        .map(Path::to_path_buf)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()))
                .join(".dsh-desktop-signing")
        });
    let lock = state.join("attempt.json");
    ensure!(
        run_directory.join("run.json").is_file(),
        "Windows signing preflight requires a supervised packaging run"
    );
    for path in [run_directory.join("fatal.json"), lock] {
        if lstat_exists(&path)? {
            bail!(
                "Windows signing preflight refused: inspect retained failure or interlock at {}; no automatic recovery",
                path.display()
            );
        }
    }
    let system_root = environment
        .get("SystemRoot")
        .map_or("C:\\Windows", String::as_str);
    let compiler = Path::new(system_root).join("Microsoft.NET/Framework64/v4.0.30319/csc.exe");
    ensure!(
        compiler.is_file(),
        "Windows signing preflight requires the local .NET Framework C# compiler"
    );
    let certificate_file = required_environment(environment, "DSH_DESKTOP_WINDOWS_CER_FILE")?;
    let sign_tool = required_environment(environment, "DSH_DESKTOP_WINDOWS_SIGNTOOL")?;
    let container = required_environment(environment, "DSH_DESKTOP_WINDOWS_KEY_CONTAINER")?
        .trim()
        .to_owned();
    required_environment(environment, "DSH_DESKTOP_WINDOWS_TOKEN_PIN")?;
    let certificate = fs::read(certificate_file)?;
    let facts = adapters.certificate_facts(&certificate).await?;
    let now = adapters.now_unix_ms();
    ensure!(
        now >= facts.valid_from_unix_ms && now <= facts.valid_to_unix_ms,
        "Windows signing preflight requires a currently valid public certificate"
    );
    let thumbprint = facts.thumbprint.to_uppercase();
    let directory = run_directory.join("signing-preflight");
    fs::create_dir(&directory)?;
    let source = directory.join("probe.cs");
    let output = directory.join("probe.exe");
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&source)?
        .write_all(PROBE_SOURCE.as_bytes())?;
    adapters.record(json!({
        "type": "signing-preflight-static",
        "compiler": compiler,
        "compilerSha256": sha256_file(&compiler)?,
        "signToolSha256": sha256_file(Path::new(sign_tool))?,
        "certificateSha256": hex::encode(Sha256::digest(&certificate)),
    }))?;
    let identity = adapters
        .inspect_identity(
            &certificate,
            &container,
            &scrub_windows_signing_environment(environment),
        )
        .await?;
    adapters.record(json!({ "type": "signing-preflight-public-identity", "result": format!("{identity:?}").to_kebab_case(), "pinSupplied": false }))?;
    ensure!(
        identity == TokenIdentityResult::Matched,
        "{}",
        identity.failure_message()
    );
    adapters
        .compile(&compiler, &source, &output, environment)
        .await?;
    ensure!(
        adapters.inspect(&output).await?.status == "NotSigned",
        "Windows signing preflight requires a new unsigned probe"
    );
    adapters.record(json!({ "type": "signing-preflight-probe", "path": output, "sha256": sha256_file(&output)? }))?;
    adapters
        .sign(SigningConfiguration {
            path: output.clone(),
            hash: "sha256".into(),
            is_nest: false,
        })
        .await?;
    let signature = adapters.inspect(&output).await?;
    ensure!(
        signature.status == "Valid"
            && signature.timestamped
            && signature
                .thumbprint
                .as_deref()
                .is_some_and(|value| value.eq_ignore_ascii_case(&thumbprint)),
        "Windows signing preflight verification failed: expected the configured certificate and a valid timestamp"
    );
    adapters.record(json!({
        "type": "signing-preflight-success",
        "status": signature.status,
        "timestamped": signature.timestamped,
        "thumbprint": signature.thumbprint,
        "sha256": sha256_file(&output)?,
        "probeExecuted": false,
    }))?;
    Ok(())
}

trait Kebab {
    fn to_kebab_case(&self) -> String;
}
impl Kebab for String {
    fn to_kebab_case(&self) -> String {
        let mut output = String::new();
        for (index, character) in self.chars().enumerate() {
            if character.is_uppercase() {
                if index != 0 {
                    output.push('-');
                }
                output.push(character.to_ascii_lowercase());
            } else {
                output.push(character);
            }
        }
        output
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrubs_credential_shaped_and_windows_signing_environment() {
        let environment = HashMap::from([
            ("PATH".into(), "safe".into()),
            ("MY_TOKEN".into(), "secret".into()),
            ("DSH_DESKTOP_WINDOWS_TOKEN_PIN".into(), "pin".into()),
        ]);
        let scrubbed = scrub_windows_signing_environment(&environment);
        assert_eq!(scrubbed.len(), 1);
        assert_eq!(scrubbed.get("PATH").unwrap(), "safe");
    }
}
