use std::collections::BTreeMap;

use dsh_prelude::{
    serde::Deserialize,
    serde_json::{self, Map, Value},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missing {
    Unavailable,
    InvalidValue,
    QueryFailed,
    Timeout,
    OutputLimit,
    Unsupported,
}

impl Missing {
    fn label(self) -> &'static str {
        match self {
            Self::Unavailable => "unavailable",
            Self::InvalidValue => "invalid-value",
            Self::QueryFailed => "query-failed",
            Self::Timeout => "timeout",
            Self::OutputLimit => "output-limit",
            Self::Unsupported => "unsupported",
        }
    }
}

pub enum PlatformData {
    Mac {
        version: Result<String, Missing>,
        cpu: Result<String, Missing>,
    },
    Windows {
        version: Result<String, Missing>,
        cpu: Result<String, Missing>,
    },
    Other(String),
}

pub struct SystemData {
    pub release: Option<String>,
    pub app_arch: String,
    pub first_cpu_model: Option<String>,
    pub logical_processors: Option<u64>,
    pub total_memory: Option<u64>,
    pub platform: PlatformData,
}

pub struct Environment {
    scalars: Map<String, Value>,
    missing: BTreeMap<&'static str, Missing>,
}

const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

fn positive(value: u64) -> Option<u64> {
    (value > 0 && value <= MAX_SAFE_INTEGER).then_some(value)
}

impl Environment {
    pub fn project(data: SystemData) -> Self {
        let mut environment = Self {
            scalars: Map::new(),
            missing: BTreeMap::new(),
        };
        let (platform, os_name) = match &data.platform {
            PlatformData::Mac { .. } => ("darwin", "macos"),
            PlatformData::Windows { .. } => ("win32", "windows"),
            PlatformData::Other(name) => (name.as_str(), name.as_str()),
        };
        environment.write("os_name", Ok(os_name));
        environment.write("app_arch", Ok(data.app_arch.as_str()));
        environment.write(
            "os_version",
            data.release
                .filter(|release| !release.is_empty())
                .map(|release| format!("{platform} {release}"))
                .ok_or(Missing::Unavailable),
        );
        environment.write(
            "cpu_model",
            data.first_cpu_model
                .as_deref()
                .map(str::trim)
                .filter(|model| !model.is_empty())
                .ok_or(Missing::Unavailable),
        );
        environment.write(
            "cpu_logical_count",
            data.logical_processors
                .and_then(positive)
                .ok_or(Missing::Unavailable),
        );
        environment.write(
            "memory_total_bytes",
            data.total_memory
                .and_then(positive)
                .ok_or(Missing::Unavailable),
        );
        match data.platform {
            PlatformData::Windows { version, cpu } => environment.windows(
                version.as_deref().map_err(|error| *error),
                cpu.as_deref().map_err(|error| *error),
            ),
            PlatformData::Mac { version, cpu } => environment.mac(
                version.as_deref().map_err(|error| *error),
                cpu.as_deref().map_err(|error| *error),
            ),
            PlatformData::Other(_) => {
                for key in [
                    "os_build",
                    "os_version_full",
                    "os_arch",
                    "cpu_physical_core_count",
                ] {
                    environment.missing.insert(key, Missing::Unsupported);
                }
            }
        }
        environment
    }

    pub fn attributes(&self) -> Map<String, Value> {
        let mut result = self.scalars.clone();
        if !self.missing.is_empty() {
            result.insert(
                "missing_fields".into(),
                self.missing
                    .iter()
                    .map(|(key, reason)| format!("{key}={}", reason.label()))
                    .collect::<Vec<_>>()
                    .join(",")
                    .into(),
            );
        }
        result
    }

    fn write<T: Into<Value>>(&mut self, key: &'static str, value: Result<T, Missing>) {
        match value {
            Ok(value) => {
                self.scalars.insert(key.into(), value.into());
            }
            Err(reason) => {
                self.missing.insert(key, reason);
            }
        }
    }

    fn windows(&mut self, version: Result<&str, Missing>, cpu: Result<&str, Missing>) {
        #[derive(Deserialize)]
        #[serde(crate = "dsh_prelude::serde")]
        struct Version {
            major: Option<u64>,
            minor: Option<u64>,
            build: Option<String>,
            revision: Option<u64>,
        }
        #[derive(Deserialize)]
        #[serde(crate = "dsh_prelude::serde")]
        struct Cpu {
            cores: Option<u64>,
            architecture: Option<i64>,
        }

        let version = version.and_then(|value| {
            let value: Version = serde_json::from_str(value).map_err(|_| Missing::InvalidValue)?;
            if value.build.as_deref().is_some_and(|value| !decimal(value)) {
                return Err(Missing::InvalidValue);
            }
            Ok(value)
        });
        self.write(
            "os_build",
            version
                .as_ref()
                .map_err(|error| *error)
                .and_then(|value| value.build.as_deref().ok_or(Missing::Unavailable)),
        );
        self.write(
            "os_version_full",
            version.and_then(|value| {
                let (Some(major), Some(minor), Some(build), Some(revision)) =
                    (value.major, value.minor, value.build, value.revision)
                else {
                    return Err(Missing::Unavailable);
                };
                Ok(format!("{major}.{minor}.{build}.{revision}"))
            }),
        );
        let cpu = cpu.and_then(|value| {
            let value: Vec<Cpu> = serde_json::from_str(value).map_err(|_| Missing::InvalidValue)?;
            if value.is_empty()
                || value
                    .iter()
                    .any(|cpu| cpu.cores.is_some_and(|count| positive(count).is_none()))
            {
                return Err(Missing::InvalidValue);
            }
            Ok(value)
        });
        self.write(
            "cpu_physical_core_count",
            cpu.as_ref().map_err(|error| *error).and_then(|processors| {
                processors
                    .iter()
                    .try_fold(0u64, |sum, cpu| sum.checked_add(cpu.cores?))
                    .and_then(positive)
                    .ok_or(Missing::Unavailable)
            }),
        );
        self.write(
            "os_arch",
            cpu.and_then(|processors| {
                let arch = processors[0].architecture;
                if processors
                    .iter()
                    .any(|processor| processor.architecture != arch)
                {
                    return Err(Missing::Unavailable);
                }
                match arch {
                    Some(0) => Ok("ia32"),
                    Some(5) => Ok("arm"),
                    Some(9) => Ok("x64"),
                    Some(12) => Ok("arm64"),
                    _ => Err(Missing::Unavailable),
                }
            }),
        );
    }

    fn mac(&mut self, version: Result<&str, Missing>, cpu: Result<&str, Missing>) {
        let version = version.map(lines);
        self.write(
            "os_version_full",
            version.as_ref().map_err(|error| *error).and_then(|values| {
                let product = values.get("ProductVersion").ok_or(Missing::InvalidValue)?;
                let (number, suffix) = product
                    .split_once(' ')
                    .map_or((*product, None), |(number, suffix)| (number, Some(suffix)));
                let extra = values
                    .get("ProductVersionExtra")
                    .copied()
                    .filter(|extra| !extra.is_empty());
                if !(2..=3).contains(&number.split('.').count()) || !number.split('.').all(decimal)
                || [suffix, extra].into_iter().flatten().any(|value| {
                    !matches!(value.as_bytes(), [b'(', letter, b')'] if letter.is_ascii_lowercase())
                }) || matches!((suffix, extra), (Some(a), Some(b)) if a != b) {
                return Err(Missing::InvalidValue);
            }
                Ok(suffix
                    .or(extra)
                    .map_or_else(|| number.to_owned(), |suffix| format!("{number} {suffix}")))
            }),
        );
        self.write(
            "os_build",
            version.and_then(|values| {
                values
                    .get("BuildVersion")
                    .copied()
                    .filter(|build| valid_mac_build(build))
                    .ok_or(Missing::InvalidValue)
            }),
        );
        let cpu = cpu.map(lines);
        self.write(
            "cpu_physical_core_count",
            cpu.as_ref().map_err(|error| *error).and_then(|values| {
                values
                    .get("hw.physicalcpu")
                    .filter(|value| decimal(value))
                    .and_then(|value| value.parse().ok())
                    .and_then(positive)
                    .ok_or(Missing::InvalidValue)
            }),
        );
        self.write(
            "os_arch",
            cpu.and_then(|values| match values.get("hw.optional.arm64").copied() {
                None | Some("0") => Ok("x64"),
                Some("1") => Ok("arm64"),
                _ => Err(Missing::InvalidValue),
            }),
        );
    }
}

fn decimal(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit())
}

fn valid_mac_build(value: &str) -> bool {
    let Some((major, tail)) = value.split_once(|ch: char| ch.is_ascii_alphabetic()) else {
        return false;
    };
    let digits = tail
        .strip_suffix(|ch: char| ch.is_ascii_lowercase())
        .unwrap_or(tail);
    decimal(major) && decimal(digits)
}

fn lines(stdout: &str) -> BTreeMap<&str, &str> {
    stdout
        .lines()
        .filter_map(|line| {
            let (key, value) = line.split_once(':')?;
            Some((key.trim(), value.trim()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    fn data(platform: PlatformData) -> SystemData {
        SystemData {
            release: Some("24.0.0".into()),
            app_arch: "x64".into(),
            first_cpu_model: Some(" Test CPU ".into()),
            logical_processors: Some(16),
            total_memory: Some(1024),
            platform,
        }
    }

    #[test]
    fn mac_reports_native_architecture_and_keeps_version_failures_independent() {
        let environment = Environment::project(data(PlatformData::Mac {
            version: Ok("ProductVersion: 15.1\nProductVersionExtra: (a)\nBuildVersion: bad".into()),
            cpu: Ok("hw.physicalcpu: 8\nhw.optional.arm64: 1".into()),
        }))
        .attributes();
        assert_eq!(environment["os_version_full"], json!("15.1 (a)"));
        assert_eq!(environment["cpu_physical_core_count"], json!(8));
        assert_eq!(environment["os_arch"], json!("arm64"));
        assert_eq!(environment["app_arch"], json!("x64"));
        assert_eq!(
            environment["missing_fields"],
            json!("os_build=invalid-value")
        );
    }

    #[test]
    fn windows_counts_physical_cores_across_sockets_without_guessing_failed_metadata() {
        let environment = Environment::project(data(PlatformData::Windows {
            version: Err(Missing::Timeout),
            cpu: Ok(r#"[{"cores":4,"architecture":9},{"cores":6,"architecture":12}]"#.into()),
        }))
        .attributes();
        assert_eq!(environment["cpu_physical_core_count"], json!(10));
        assert_eq!(
            environment["missing_fields"],
            json!("os_arch=unavailable,os_build=timeout,os_version_full=timeout")
        );
    }
}
