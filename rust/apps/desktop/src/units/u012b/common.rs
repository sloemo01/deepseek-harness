//! Shared native primitives for the Desktop packaging script migration.
//!
//! The TypeScript scripts compose small filesystem, digest, environment, YAML,
//! and process helpers. Keeping those primitives here makes the script ports
//! behaviorally inspectable without introducing a JavaScript runtime.

use dsh_prelude::{
    anyhow,
    anyhow::anyhow,
    serde::{Deserialize, Serialize},
    serde_json::{self, Value},
};
use std::{
    collections::{BTreeMap, HashMap},
    ffi::OsStr,
    fmt, fs, io,
    path::{Component, Path, PathBuf},
    process::{Command, Output, Stdio},
};

/// Environment maps are represented in sorted order so snapshots and journal
/// output are deterministic.
pub type Environment = BTreeMap<String, String>;

pub type Result<T> = anyhow::Result<T>;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct Target {
    pub platform: String,
    pub arch: String,
}

impl Target {
    pub fn new(platform: &str, arch: &str) -> Self {
        Self {
            platform: platform.to_owned(),
            arch: arch.to_owned(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "kebab-case")]
pub enum DesktopTargetName {
    MacArm64,
    MacX64,
    WinX64,
}

impl DesktopTargetName {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MacArm64 => "mac-arm64",
            Self::MacX64 => "mac-x64",
            Self::WinX64 => "win-x64",
        }
    }

    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "mac-arm64" => Ok(Self::MacArm64),
            "mac-x64" => Ok(Self::MacX64),
            "win-x64" => Ok(Self::WinX64),
            other => Err(anyhow!("desktop upload: unsupported target {other}")),
        }
    }

    pub fn platform(self) -> Target {
        match self {
            Self::MacArm64 => Target::new("darwin", "arm64"),
            Self::MacX64 => Target::new("darwin", "x64"),
            Self::WinX64 => Target::new("win32", "x64"),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "lowercase")]
pub enum UpdateChannel {
    Nightly,
    Stable,
}

impl UpdateChannel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Nightly => "nightly",
            Self::Stable => "stable",
        }
    }
}

impl fmt::Display for UpdateChannel {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output.write_str(self.as_str())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "lowercase")]
pub enum UpdateEnvironment {
    Test,
    Production,
}

impl UpdateEnvironment {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Test => "test",
            Self::Production => "production",
        }
    }
}

impl fmt::Display for UpdateEnvironment {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output.write_str(self.as_str())
    }
}

pub fn resolve_desktop_update_channel(env: &Environment) -> Result<UpdateChannel> {
    match env
        .get("DSH_DESKTOP_UPDATE_CHANNEL")
        .map(String::as_str)
        .unwrap_or("nightly")
    {
        "nightly" => Ok(UpdateChannel::Nightly),
        "stable" => Ok(UpdateChannel::Stable),
        _ => Err(anyhow!("desktop auto-update: invalid update channel")),
    }
}

pub fn resolve_desktop_auto_update_environment(env: &Environment) -> Result<UpdateEnvironment> {
    match env
        .get("DSH_DESKTOP_AUTO_UPDATE_ENV")
        .map(|value| value.trim())
        .unwrap_or("test")
    {
        "" | "test" => Ok(UpdateEnvironment::Test),
        "production" => Ok(UpdateEnvironment::Production),
        _ => Err(anyhow!(
            "desktop auto-update: DSH_DESKTOP_AUTO_UPDATE_ENV must be \"test\" or \"production\""
        )),
    }
}

pub fn desktop_latest_installer_filename(target: DesktopTargetName) -> Result<String> {
    Ok(format!(
        "dsh-latest-{}-{}.{}",
        if target == DesktopTargetName::WinX64 {
            "windows"
        } else {
            "macos"
        },
        if target == DesktopTargetName::MacArm64 {
            "arm64"
        } else {
            "x64"
        },
        if target == DesktopTargetName::WinX64 {
            "exe"
        } else {
            "dmg"
        }
    ))
}

pub fn desktop_website_installer_url(target: DesktopTargetName) -> Result<String> {
    Ok(format!(
        "https://download.deepseek.com/desktop/{}",
        desktop_latest_installer_filename(target)?
    ))
}

pub fn desktop_build_record_filename(target: DesktopTargetName) -> String {
    format!("{}-release.json", target.as_str())
}

pub fn desktop_update_metadata_filename(
    version: &str,
    platform: &str,
    channel: UpdateChannel,
) -> Result<String> {
    if !valid_semver(version) {
        return Err(anyhow!(
            "desktop auto-update: invalid Desktop version {}",
            serde_json::to_string(version)?
        ));
    }
    if platform != "darwin" && platform != "win32" {
        return Err(anyhow!(
            "desktop auto-update: unsupported metadata platform {platform}"
        ));
    }
    Ok(format!(
        "{}{}.yml",
        channel.as_str(),
        if platform == "darwin" { "-mac" } else { "" }
    ))
}

pub fn required_environment_value<'a>(env: &'a Environment, name: &str) -> Result<&'a str> {
    let value = env.get(name).map(|value| value.trim()).unwrap_or("");
    if value.is_empty() {
        return Err(anyhow!(
            "desktop auto-update: {name} must be set to a non-empty value"
        ));
    }
    Ok(value)
}

pub fn https_origin(value: &str, name: &str) -> Result<String> {
    let parsed = url::Url::parse(value)
        .map_err(|_| anyhow!("desktop auto-update: {name} must be an absolute HTTPS origin"))?;
    if parsed.scheme() != "https"
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.path() != "/"
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err(anyhow!(
            "desktop auto-update: {name} must be an absolute HTTPS origin without a path, credentials, query, or fragment"
        ));
    }
    Ok(parsed.origin().ascii_serialization())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct UploadConfig {
    pub environment: UpdateEnvironment,
    pub origin: String,
    pub bucket: String,
    pub secret_id_env_name: String,
    pub secret_key_env_name: String,
}

pub fn resolve_desktop_upload_config(
    env: &Environment,
    platform: &str,
    arch: &str,
) -> Result<UploadConfig> {
    let target = match (platform, arch) {
        ("darwin", "arm64") => DesktopTargetName::MacArm64,
        ("darwin", "x64") => DesktopTargetName::MacX64,
        ("win32", "x64") => DesktopTargetName::WinX64,
        _ => {
            return Err(anyhow!(
                "desktop auto-update: unsupported target {platform}-{arch}"
            ));
        }
    };
    let environment = resolve_desktop_auto_update_environment(env)?;
    let (origin, bucket, sid, key) = if environment == UpdateEnvironment::Test {
        (
            https_origin(
                required_environment_value(env, "DOWNLOAD_TEST_ORIGIN")?,
                "DOWNLOAD_TEST_ORIGIN",
            )?,
            required_environment_value(env, "DOWNLOAD_TEST_COS_BUCKET")?.to_owned(),
            "DOWNLOAD_TEST_COS_SECRET_ID",
            "DOWNLOAD_TEST_COS_SECRET_KEY",
        )
    } else {
        (
            "https://download.deepseek.com".to_owned(),
            required_environment_value(env, "DOWNLOAD_PROD_COS_BUCKET")?.to_owned(),
            "DOWNLOAD_PROD_COS_SECRET_ID",
            "DOWNLOAD_PROD_COS_SECRET_KEY",
        )
    };
    let prefix = if environment == UpdateEnvironment::Test {
        let release_id = required_environment_value(env, "DOWNLOAD_TEST_RELEASE_ID")?;
        if !release_id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
            || release_id.len() != 32
        {
            return Err(anyhow!(
                "desktop auto-update: DOWNLOAD_TEST_RELEASE_ID must contain 32 lowercase hexadecimal characters"
            ));
        }
        format!("desktop/test/{release_id}/{}", target.as_str())
    } else {
        format!("desktop/{}", target.as_str())
    };
    Ok(UploadConfig {
        environment,
        origin: format!("{origin}/{prefix}"),
        bucket,
        secret_id_env_name: sid.to_owned(),
        secret_key_env_name: key.to_owned(),
    })
}

pub fn desktop_releases_root(env: &Environment) -> Result<PathBuf> {
    let configured = env
        .get("DSH_PACKAGING_CONFIG_DIR")
        .ok_or_else(|| anyhow!("desktop retention: DSH_PACKAGING_CONFIG_DIR is required"))?;
    let configured_path = PathBuf::from(configured);
    let root = env
        .get("DSH_DESKTOP_RELEASES_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            configured_path
                .parent()
                .unwrap_or_else(|| Path::new("/"))
                .join("releases")
        });
    if !configured_path.is_absolute() || !root.is_absolute() {
        return Err(anyhow!(
            "desktop retention: machine directories must be absolute"
        ));
    }
    Ok(root)
}

pub fn parse_env(contents: &str) -> Result<Environment> {
    let mut output = Environment::new();
    for raw in contents
        .strip_prefix('\u{feff}')
        .unwrap_or(contents)
        .lines()
    {
        let line = raw.trim_end();
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let mut end = line.len();
        let mut quote: Option<u8> = None;
        let bytes = line.as_bytes();
        for index in 0..bytes.len() {
            match bytes[index] {
                b'\'' | b'"' | b'`' => {
                    if quote == Some(bytes[index]) {
                        quote = None;
                    } else if quote.is_none() {
                        quote = Some(bytes[index]);
                    }
                }
                b'#' if quote.is_none() && index > 0 && bytes[index - 1].is_ascii_whitespace() => {
                    end = index;
                    break;
                }
                _ => {}
            }
        }
        let line = line[..end].trim();
        if line.is_empty() {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((name, mut value)) = line.split_once('=') else {
            return Err(anyhow!("invalid dotenv syntax"));
        };
        let name = name.trim();
        if name.is_empty()
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        {
            return Err(anyhow!("invalid dotenv syntax"));
        }
        value = value.trim();
        let parsed = if value.len() >= 2
            && ((value.starts_with('"') && value.ends_with('"'))
                || (value.starts_with('\'') && value.ends_with('\''))
                || (value.starts_with('`') && value.ends_with('`')))
        {
            let body = &value[1..value.len() - 1];
            if value.starts_with('"') || value.starts_with('`') {
                let mut out = String::new();
                let mut chars = body.chars();
                while let Some(character) = chars.next() {
                    if character != '\\' {
                        out.push(character);
                        continue;
                    }
                    match chars.next() {
                        Some('n') => out.push('\n'),
                        Some('r') => out.push('\r'),
                        Some('t') => out.push('\t'),
                        Some(other) => out.push(other),
                        None => out.push('\\'),
                    }
                }
                out
            } else {
                body.to_owned()
            }
        } else {
            value.to_owned()
        };
        output.insert(name.to_owned(), parsed);
    }
    Ok(output)
}

pub fn object(value: &Value) -> Result<&serde_json::Map<String, Value>> {
    value.as_object().ok_or_else(|| anyhow!("expected object"))
}

pub fn object_with_label<'a>(
    value: &'a Value,
    label: &str,
) -> Result<&'a serde_json::Map<String, Value>> {
    value
        .as_object()
        .filter(|_| !value.is_array())
        .ok_or_else(|| anyhow!("desktop macOS update config: {label} must be an object"))
}

pub fn yaml_scalar(text: &str, key: &str) -> Option<String> {
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with('#') || trimmed.starts_with('-') {
            continue;
        }
        if let Some((name, value)) = trimmed.split_once(':') {
            if name.trim() == key {
                let value = value.trim();
                return Some(
                    value
                        .strip_prefix('"')
                        .and_then(|v| v.strip_suffix('"'))
                        .or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
                        .unwrap_or(value)
                        .to_owned(),
                );
            }
        }
    }
    None
}

pub fn yaml_top_level(text: &str) -> HashMap<String, Value> {
    let mut output = HashMap::new();
    for line in text.lines() {
        if line.starts_with(' ') || line.starts_with('\t') || line.trim_start().starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        let parsed = if value.is_empty() {
            Value::Null
        } else if let Ok(number) = value.parse::<i64>() {
            Value::from(number)
        } else if let Ok(number) = value.parse::<f64>() {
            serde_json::Number::from_f64(number).map_or(Value::Null, Value::Number)
        } else if value == "true" || value == "false" {
            Value::Bool(value == "true")
        } else {
            Value::String(
                value
                    .strip_prefix('"')
                    .and_then(|v| v.strip_suffix('"'))
                    .or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
                    .unwrap_or(value)
                    .replace("\\n", "\n")
                    .replace("\\\"", "\""),
            )
        };
        output.insert(key.trim().to_owned(), parsed);
    }
    output
}

pub fn yaml_quote(value: &str) -> String {
    if value.is_empty()
        || value.bytes().any(|byte| byte < 0x20 || byte == b'#')
        || value != value.trim()
        || value.parse::<f64>().is_ok()
        || value == "true"
        || value == "false"
        || value == "null"
    {
        format!(
            "\"{}\"",
            value
                .replace('\\', "\\\\")
                .replace('"', "\\\"")
                .replace('\n', "\\n")
        )
    } else {
        value.to_owned()
    }
}

pub fn base64_encode(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let first = chunk[0];
        let second = chunk.get(1).copied().unwrap_or(0);
        let third = chunk.get(2).copied().unwrap_or(0);
        output.push(ALPHABET[(first >> 2) as usize] as char);
        output.push(ALPHABET[(((first & 3) << 4) | (second >> 4)) as usize] as char);
        output.push(if chunk.len() > 1 {
            ALPHABET[(((second & 15) << 2) | (third >> 6)) as usize] as char
        } else {
            '='
        });
        output.push(if chunk.len() > 2 {
            ALPHABET[(third & 63) as usize] as char
        } else {
            '='
        });
    }
    output
}

pub fn base64_decode(value: &str) -> Result<Vec<u8>> {
    let clean = value.trim();
    if clean.len() % 4 != 0 {
        return Err(anyhow!("invalid base64"));
    }
    let mut output = Vec::with_capacity(clean.len() / 4 * 3);
    for chunk in clean.as_bytes().chunks(4) {
        let mut bits = 0u32;
        let mut padding = 0usize;
        for (index, byte) in chunk.iter().enumerate() {
            let digit = match byte {
                b'A'..=b'Z' => byte - b'A',
                b'a'..=b'z' => byte - b'a' + 26,
                b'0'..=b'9' => byte - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                b'=' if index >= 2 => {
                    padding += 1;
                    0
                }
                _ => return Err(anyhow!("invalid base64")),
            };
            bits = (bits << 6) | u32::from(digit);
        }
        output.push((bits >> 16) as u8);
        if padding < 2 {
            output.push((bits >> 8) as u8);
        }
        if padding < 1 {
            output.push(bits as u8);
        }
    }
    Ok(output)
}

pub fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push(HEX[(byte >> 4) as usize] as char);
        output.push(HEX[(byte & 15) as usize] as char);
    }
    output
}

const K32: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    let mut h = [
        0x6a09e667u32,
        0xbb67ae85,
        0x3c6ef372,
        0xa54ff53a,
        0x510e527f,
        0x9b05688c,
        0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (bytes.len() as u64).wrapping_mul(8);
    let mut message = bytes.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_be_bytes());
    for block in message.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (index, word) in w.iter_mut().take(16).enumerate() {
            *word = u32::from_be_bytes(block[index * 4..index * 4 + 4].try_into().unwrap());
        }
        for index in 16..64 {
            let s0 = w[index - 15].rotate_right(7)
                ^ w[index - 15].rotate_right(18)
                ^ (w[index - 15] >> 3);
            let s1 = w[index - 2].rotate_right(17)
                ^ w[index - 2].rotate_right(19)
                ^ (w[index - 2] >> 10);
            w[index] = w[index - 16]
                .wrapping_add(s0)
                .wrapping_add(w[index - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for index in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K32[index])
                .wrapping_add(w[index]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    let mut output = [0u8; 32];
    for (index, value) in h.iter().enumerate() {
        output[index * 4..index * 4 + 4].copy_from_slice(&value.to_be_bytes());
    }
    output
}

const K64: [u64; 80] = [
    0x428a2f98d728ae22,
    0x7137449123ef65cd,
    0xb5c0fbcfec4d3b2f,
    0xe9b5dba58189dbbc,
    0x3956c25bf348b538,
    0x59f111f1b605d019,
    0x923f82a4af194f9b,
    0xab1c5ed5da6d8118,
    0xd807aa98a3030242,
    0x12835b0145706fbe,
    0x243185be4ee4b28c,
    0x550c7dc3d5ffb4e2,
    0x72be5d74f27b896f,
    0x80deb1fe3b1696b1,
    0x9bdc06a725c71235,
    0xc19bf174cf692694,
    0xe49b69c19ef14ad2,
    0xefbe4786384f25e3,
    0x0fc19dc68b8cd5b5,
    0x240ca1cc77ac9c65,
    0x2de92c6f592b0275,
    0x4a7484aa6ea6e483,
    0x5cb0a9dcbd41fbd4,
    0x76f988da831153b5,
    0x983e5152ee66dfab,
    0xa831c66d2db43210,
    0xb00327c898fb213f,
    0xbf597fc7beef0ee4,
    0xc6e00bf33da88fc2,
    0xd5a79147930aa725,
    0x06ca6351e003826f,
    0x142929670a0e6e70,
    0x27b70a8546d22ffc,
    0x2e1b21385c26c926,
    0x4d2c6dfc5ac42aed,
    0x53380d139d95b3df,
    0x650a73548baf63de,
    0x766a0abb3c77b2a8,
    0x81c2c92e47edaee6,
    0x92722c851482353b,
    0xa2bfe8a14cf10364,
    0xa81a664bbc423001,
    0xc24b8b70d0f89791,
    0xc76c51a30654be30,
    0xd192e819d6ef5218,
    0xd69906245565a910,
    0xf40e35855771202a,
    0x106aa07032bbd1b8,
    0x19a4c116b8d2d0c8,
    0x1e376c085141ab53,
    0x2748774cdf8eeb99,
    0x34b0bcb5e19b48a8,
    0x391c0cb3c5c95a63,
    0x4ed8aa4ae3418acb,
    0x5b9cca4f7763e373,
    0x682e6ff3d6b2b8a3,
    0x748f82ee5defb2fc,
    0x78a5636f43172f60,
    0x84c87814a1f0ab72,
    0x8cc702081a6439ec,
    0x90befffa23631e28,
    0xa4506cebde82bde9,
    0xbef9a3f7b2c67915,
    0xc67178f2e372532b,
    0xca273eceea26619c,
    0xd186b8c721c0c207,
    0xeada7dd6cde0eb1e,
    0xf57d4f7fee6ed178,
    0x06f067aa72176fba,
    0x0a637dc5a2c898a6,
    0x113f9804bef90dae,
    0x1b710b35131c471b,
    0x28db77f523047d84,
    0x32caab7b40c72493,
    0x3c9ebe0a15c9bebc,
    0x431d67c49c100d4c,
    0x4cc5d4becb3e42b6,
    0x597f299cfc657e2a,
    0x5fcb6fab3ad6faec,
    0x6c44198c4a475817,
];

pub fn sha512(bytes: &[u8]) -> [u8; 64] {
    let mut h = [
        0x6a09e667f3bcc908u64,
        0xbb67ae8584caa73b,
        0x3c6ef372fe94f82b,
        0xa54ff53a5f1d36f1,
        0x510e527fade682d1,
        0x9b05688c2b3e6c1f,
        0x1f83d9abfb41bd6b,
        0x5be0cd19137e2179,
    ];
    let bit_len = (bytes.len() as u128).wrapping_mul(8);
    let mut message = bytes.to_vec();
    message.push(0x80);
    while message.len() % 128 != 112 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_be_bytes());
    for block in message.chunks_exact(128) {
        let mut w = [0u64; 80];
        for (index, word) in w.iter_mut().take(16).enumerate() {
            *word = u64::from_be_bytes(block[index * 8..index * 8 + 8].try_into().unwrap());
        }
        for index in 16..80 {
            let s0 = w[index - 15].rotate_right(1)
                ^ w[index - 15].rotate_right(8)
                ^ (w[index - 15] >> 7);
            let s1 =
                w[index - 2].rotate_right(19) ^ w[index - 2].rotate_right(61) ^ (w[index - 2] >> 6);
            w[index] = w[index - 16]
                .wrapping_add(s0)
                .wrapping_add(w[index - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for index in 0..80 {
            let s1 = e.rotate_right(14) ^ e.rotate_right(18) ^ e.rotate_right(41);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K64[index])
                .wrapping_add(w[index]);
            let s0 = a.rotate_right(28) ^ a.rotate_right(34) ^ a.rotate_right(39);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    let mut output = [0u8; 64];
    for (index, value) in h.iter().enumerate() {
        output[index * 8..index * 8 + 8].copy_from_slice(&value.to_be_bytes());
    }
    output
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex_encode(&sha256(bytes))
}

pub fn sha512_base64(bytes: &[u8]) -> String {
    base64_encode(&sha512(bytes))
}

pub async fn file_sha512_base64(path: impl AsRef<Path>) -> Result<String> {
    let bytes = dsh_prelude::tokio::fs::read(path).await?;
    Ok(sha512_base64(&bytes))
}

pub fn file_sha512_base64_sync(path: impl AsRef<Path>) -> Result<String> {
    Ok(sha512_base64(&fs::read(path)?))
}

pub fn valid_semver(version: &str) -> bool {
    parse_semver(version).is_some()
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SemVersion {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub prerelease: Vec<String>,
}

pub fn parse_semver(version: &str) -> Option<SemVersion> {
    let (main, pre) = version
        .split_once('-')
        .map_or((version, None), |(m, p)| (m, Some(p)));
    if pre.is_some_and(|p| p.contains('+')) || main.contains('+') {
        return None;
    }
    let mut parts = main.split('.');
    let parse_num = |part: Option<&str>| -> Option<u64> {
        let part = part?;
        if part.is_empty()
            || (part.len() > 1 && part.starts_with('0'))
            || !part.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        part.parse().ok()
    };
    let major = parse_num(parts.next())?;
    let minor = parse_num(parts.next())?;
    let patch = parse_num(parts.next())?;
    if parts.next().is_some() {
        return None;
    }
    let prerelease = pre.map_or_else(Vec::new, |value| {
        value.split('.').map(str::to_owned).collect()
    });
    if pre.is_some()
        && prerelease.iter().any(|part| {
            part.is_empty()
                || !part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                || (part.len() > 1
                    && part.starts_with('0')
                    && part.bytes().all(|byte| byte.is_ascii_digit()))
        })
    {
        return None;
    }
    Some(SemVersion {
        major,
        minor,
        patch,
        prerelease,
    })
}

pub fn compare_semver(left: &str, right: &str) -> Option<std::cmp::Ordering> {
    let a = parse_semver(left)?;
    let b = parse_semver(right)?;
    use std::cmp::Ordering::*;
    for part in [
        a.major.cmp(&b.major),
        a.minor.cmp(&b.minor),
        a.patch.cmp(&b.patch),
    ] {
        if part != Equal {
            return Some(part);
        }
    }
    match (a.prerelease.is_empty(), b.prerelease.is_empty()) {
        (true, true) => Some(Equal),
        (true, false) => Some(Greater),
        (false, true) => Some(Less),
        (false, false) => {
            for (x, y) in a.prerelease.iter().zip(&b.prerelease) {
                let xn = x.parse::<u64>().ok();
                let yn = y.parse::<u64>().ok();
                let ordering = match (xn, yn) {
                    (Some(x), Some(y)) => x.cmp(&y),
                    (Some(_), None) => Less,
                    (None, Some(_)) => Greater,
                    (None, None) => x.cmp(y),
                };
                if ordering != Equal {
                    return Some(ordering);
                }
            }
            Some(a.prerelease.len().cmp(&b.prerelease.len()))
        }
    }
}

pub fn validate_desktop_build_version(
    build_version: &str,
    product_version: &str,
) -> Result<String> {
    let build = parse_semver(build_version).ok_or_else(|| {
        anyhow!("desktop build version: build version {build_version} is not a version")
    })?;
    let product = parse_semver(product_version).ok_or_else(|| {
        anyhow!("desktop build version: product version {product_version} is not a version")
    })?;
    if build_version == product_version {
        return Ok(build_version.to_owned());
    }
    if (build.major, build.minor, build.patch) != (product.major, product.minor, product.patch) {
        return Err(anyhow!(
            "desktop build version: {build_version} must extend product version {product_version}"
        ));
    }
    let required = if product.prerelease.is_empty() {
        vec!["test".to_owned()]
    } else {
        product.prerelease.clone()
    };
    let extends = build.prerelease.len() > required.len()
        && required
            .iter()
            .zip(&build.prerelease)
            .all(|(left, right)| left == right);
    if !extends {
        return Err(anyhow!(
            "desktop build version: {build_version} must extend {product_version} as {}<date>.<sequence> or {}<date>.<run>.<attempt>",
            desktop_build_version_prefix(product_version)?,
            desktop_build_version_prefix(product_version)?
        ));
    }
    Ok(build_version.to_owned())
}

pub fn desktop_build_version_prefix(product_version: &str) -> Result<String> {
    let product = parse_semver(product_version).ok_or_else(|| {
        anyhow!("desktop build version: product version {product_version} is not a version")
    })?;
    let release = product_version.split('-').next().unwrap_or(product_version);
    let fields = if product.prerelease.is_empty() {
        vec!["test".to_owned()]
    } else {
        product.prerelease
    };
    Ok(format!("{release}-{}.", fields.join(".")))
}

pub fn command_output(
    command: impl AsRef<OsStr>,
    args: &[impl AsRef<OsStr>],
    cwd: Option<&Path>,
) -> Result<Output> {
    let mut process = Command::new(command);
    process
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .stdout(Stdio::piped());
    if let Some(cwd) = cwd {
        process.current_dir(cwd);
    }
    Ok(process.output()?)
}

pub fn command_stdout(command: &str, args: &[&str], cwd: Option<&Path>) -> Result<String> {
    let output = command_output(command, args, cwd)?;
    if !output.status.success() {
        return Err(anyhow!(
            "{command} {} failed (status {:?}): {}",
            args.first().copied().unwrap_or(""),
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(String::from_utf8(output.stdout)?)
}

pub fn normalize_slashes(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

pub fn relative_to(root: &Path, path: &Path) -> Result<PathBuf> {
    Ok(path.strip_prefix(root).unwrap_or(path).to_path_buf())
}

pub fn path_inside(root: &Path, file: &Path) -> bool {
    let suffix = match file.strip_prefix(root) {
        Ok(suffix) => suffix,
        Err(_) => return false,
    };
    suffix
        .components()
        .all(|part| !matches!(part, Component::ParentDir))
}

pub fn safe_relative_portable(path: &str) -> Result<Vec<&str>> {
    if path.is_empty() || path.contains('\\') || path.contains(':') || Path::new(path).is_absolute()
    {
        return Err(anyhow!(
            "desktop runtime: invalid relative path {}",
            serde_json::to_string(path)?
        ));
    }
    let parts: Vec<_> = path.split('/').collect();
    if parts
        .iter()
        .any(|part| part.is_empty() || *part == "." || *part == "..")
    {
        return Err(anyhow!(
            "desktop runtime: invalid relative path {}",
            serde_json::to_string(path)?
        ));
    }
    Ok(parts)
}

pub fn html_markdown_escape(value: &str) -> String {
    value
        .chars()
        .map(|character| match character {
            '&' | '<' | '>' | '"' | '\'' | '|' | '`' | '\r' | '\n' | '\\' | '*' | '_' | '['
            | ']' | '(' | ')' | '!' | '~' | ':' => {
                format!("&#{};", character as u32)
            }
            _ => character.to_string(),
        })
        .collect()
}

pub fn redact(text: &str, secrets: &[impl AsRef<str>]) -> String {
    let mut output = text.to_owned();
    for secret in secrets {
        let secret = secret.as_ref();
        if !secret.is_empty() {
            output = output.replace(secret, "<redacted>");
        }
    }
    output
}

pub fn scrub_sensitive_environment(env: &Environment) -> Environment {
    env.iter()
        .filter(|(name, _)| {
            let upper = name.to_ascii_uppercase();
            !(upper.contains("KEY")
                || upper.contains("SECRET")
                || upper.contains("TOKEN")
                || upper.contains("PASSWORD")
                || upper == "NODE_OPTIONS"
                || upper == "NODE_PATH"
                || upper == "PSMODULEPATH")
        })
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

pub fn io_error(path: &Path, operation: &str, error: io::Error) -> anyhow::Error {
    anyhow!("{operation} {}: {error}", path.display())
}

pub async fn write_exclusive(path: impl AsRef<Path>, contents: &str) -> Result<()> {
    use dsh_prelude::tokio::io::AsyncWriteExt;
    let mut options = dsh_prelude::tokio::fs::OpenOptions::new();
    options.write(true).create_new(true);
    let mut file = options.open(path).await?;
    file.write_all(contents.as_bytes()).await?;
    file.flush().await?;
    Ok(())
}

pub fn write_exclusive_sync(
    path: impl AsRef<Path>,
    contents: &str,
    mode: Option<u32>,
) -> Result<()> {
    use std::io::Write;
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if let Some(mode) = mode {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(mode);
    }
    let mut file = options.open(path)?;
    file.write_all(contents.as_bytes())?;
    file.flush()?;
    Ok(())
}

pub fn is_regular_not_link(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|metadata| metadata.file_type().is_file() && !metadata.file_type().is_symlink())
        .unwrap_or(false)
}

pub fn process_running(pid: u32) -> bool {
    #[cfg(unix)]
    {
        use std::process::Command;
        Command::new("/bin/kill")
            .args(["-0", &pid.to_string()])
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digest_vectors() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha512_base64(b"abc"),
            "3a81oZNherrMQXNJriBBMRLm+k6JqX6iCp7u5ktV05ohkpkqJ0/BqDa6PCOj/uu9RU1EI2Q86A4qmslPpUyknw=="
        );
    }

    #[test]
    fn base64_round_trip() {
        for bytes in [b"".as_slice(), b"f", b"fo", b"foo", b"hello world"] {
            assert_eq!(base64_decode(&base64_encode(bytes)).unwrap(), bytes);
        }
    }

    #[test]
    fn semver() {
        assert!(valid_semver("1.2.3-alpha.20260916.1"));
        assert!(!valid_semver("1.2.3+build"));
        assert_eq!(
            compare_semver("1.0.1", "1.0.0"),
            Some(std::cmp::Ordering::Greater)
        );
    }
}
