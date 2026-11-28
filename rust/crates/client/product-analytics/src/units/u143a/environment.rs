//! Static Desktop environment fields, independent of account and credential availability.

use std::collections::BTreeMap;
use std::path::Path;

use dsh_prelude::{
    futures::future::join,
    serde::{Deserialize, Deserializer, Serialize},
    serde_json::{self, Map, Value},
};

use super::environment_query::{MissingReason, QueryOptions, query_environment};

/// Compatibility spelling used by the first migration implementation.
pub type Missing = MissingReason;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlatformData {
    Mac {
        version: Result<String, MissingReason>,
        cpu: Result<String, MissingReason>,
    },
    Windows {
        version: Result<String, MissingReason>,
        cpu: Result<String, MissingReason>,
    },
    Other(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemData {
    pub release: Option<String>,
    pub app_arch: String,
    pub first_cpu_model: Option<String>,
    pub logical_processors: Option<u64>,
    pub total_memory: Option<u64>,
    pub platform: PlatformData,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Environment {
    scalars: Map<String, Value>,
    missing: BTreeMap<&'static str, MissingReason>,
}

/// Approved environment fields that can carry a failure reason.
///
/// Variant order is the lexicographic wire-key order used when failures are encoded as the
/// telemetry `missing_fields` scalar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "snake_case")]
pub enum EnvironmentField {
    CpuLogicalCount,
    CpuModel,
    CpuPhysicalCoreCount,
    MemoryTotalBytes,
    OsArch,
    OsBuild,
    OsVersion,
    OsVersionFull,
}

impl EnvironmentField {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CpuLogicalCount => "cpu_logical_count",
            Self::CpuModel => "cpu_model",
            Self::CpuPhysicalCoreCount => "cpu_physical_core_count",
            Self::MemoryTotalBytes => "memory_total_bytes",
            Self::OsArch => "os_arch",
            Self::OsBuild => "os_build",
            Self::OsVersion => "os_version",
            Self::OsVersionFull => "os_version_full",
        }
    }

    fn from_key(key: &'static str) -> Self {
        match key {
            "cpu_logical_count" => Self::CpuLogicalCount,
            "cpu_model" => Self::CpuModel,
            "cpu_physical_core_count" => Self::CpuPhysicalCoreCount,
            "memory_total_bytes" => Self::MemoryTotalBytes,
            "os_arch" => Self::OsArch,
            "os_build" => Self::OsBuild,
            "os_version" => Self::OsVersion,
            "os_version_full" => Self::OsVersionFull,
            _ => unreachable!("environment projection writes only approved failure fields"),
        }
    }
}

/// Approved scalar environment attributes with structured per-field failure reasons.
///
/// This is the Rust representation of the `EnvironmentAttributes` interface returned by the
/// TypeScript `collectEnvironment`; Host emission flattens `missing_fields` into its wire scalar.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct EnvironmentAttributes {
    /// Platform name: windows, macos, or the unsupported Node platform.
    pub os_name: String,
    /// Legacy platform and kernel release string.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub os_version: Option<String>,
    /// Windows major.minor.build.revision or macOS product version.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub os_version_full: Option<String>,
    /// Windows build or macOS product build.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub os_build: Option<String>,
    /// Native system architecture, independent of process emulation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub os_arch: Option<String>,
    /// Architecture of the running application binary.
    pub app_arch: String,
    /// Model reported by the first logical processor.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu_model: Option<String>,
    /// System-reported logical processor count, not available parallelism.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu_logical_count: Option<u64>,
    /// Total physical cores across CPU sockets; never inferred from logical processors.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu_physical_core_count: Option<u64>,
    /// Total physical memory in bytes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_total_bytes: Option<u64>,
    /// Only failed fields, with no raw commands, output, or errors.
    #[serde(default)]
    pub missing_fields: BTreeMap<EnvironmentField, MissingReason>,
}

impl EnvironmentAttributes {
    /// Attributes in the exact shape spread into a telemetry record: scalar metadata plus the
    /// sorted comma-separated `missing_fields` wire representation only when non-empty.
    pub fn telemetry_attributes(&self) -> Map<String, Value> {
        let mut result = Map::new();
        result.insert("os_name".into(), self.os_name.clone().into());
        result.insert("app_arch".into(), self.app_arch.clone().into());
        if let Some(value) = &self.os_version {
            result.insert("os_version".into(), value.clone().into());
        }
        if let Some(value) = &self.os_version_full {
            result.insert("os_version_full".into(), value.clone().into());
        }
        if let Some(value) = &self.os_build {
            result.insert("os_build".into(), value.clone().into());
        }
        if let Some(value) = &self.os_arch {
            result.insert("os_arch".into(), value.clone().into());
        }
        if let Some(value) = &self.cpu_model {
            result.insert("cpu_model".into(), value.clone().into());
        }
        if let Some(value) = self.cpu_logical_count {
            result.insert("cpu_logical_count".into(), value.into());
        }
        if let Some(value) = self.cpu_physical_core_count {
            result.insert("cpu_physical_core_count".into(), value.into());
        }
        if let Some(value) = self.memory_total_bytes {
            result.insert("memory_total_bytes".into(), value.into());
        }
        if !self.missing_fields.is_empty() {
            result.insert(
                "missing_fields".into(),
                self.missing_fields
                    .iter()
                    .map(|(key, reason)| format!("{}={}", key.as_str(), reason.as_str()))
                    .collect::<Vec<_>>()
                    .join(",")
                    .into(),
            );
        }
        result
    }
}

const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

fn positive(value: u64) -> Option<u64> {
    (value > 0 && value <= MAX_SAFE_INTEGER).then_some(value)
}

impl Environment {
    /// Project already collected operating-system data into the approved scalar attribute shape.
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
                .map(|release| format!("{platform} {release}"))
                .ok_or(MissingReason::Unavailable),
        );
        environment.write(
            "cpu_model",
            data.first_cpu_model
                .as_deref()
                .map(str::trim)
                .filter(|model| !model.is_empty())
                .ok_or(MissingReason::Unavailable),
        );
        environment.write(
            "cpu_logical_count",
            data.logical_processors
                .and_then(positive)
                .ok_or(MissingReason::Unavailable),
        );
        environment.write(
            "memory_total_bytes",
            data.total_memory
                .and_then(positive)
                .ok_or(MissingReason::Unavailable),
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
                    environment.missing.insert(key, MissingReason::Unsupported);
                }
            }
        }
        environment
    }

    /// Approved scalar attributes; missing fields are encoded as one sorted scalar.
    pub fn attributes(&self) -> Map<String, Value> {
        self.structured_attributes().telemetry_attributes()
    }

    /// The still-structured failures. Host emission turns them into the wire scalar.
    pub fn missing_fields(&self) -> &BTreeMap<&'static str, MissingReason> {
        &self.missing
    }

    /// Convert the internal projection into the source package's structured collection result.
    pub fn structured_attributes(&self) -> EnvironmentAttributes {
        fn string(scalars: &Map<String, Value>, key: &str) -> Option<String> {
            scalars.get(key)?.as_str().map(str::to_owned)
        }
        fn number(scalars: &Map<String, Value>, key: &str) -> Option<u64> {
            scalars.get(key)?.as_u64()
        }
        EnvironmentAttributes {
            os_name: string(&self.scalars, "os_name").unwrap_or_default(),
            os_version: string(&self.scalars, "os_version"),
            os_version_full: string(&self.scalars, "os_version_full"),
            os_build: string(&self.scalars, "os_build"),
            os_arch: string(&self.scalars, "os_arch"),
            app_arch: string(&self.scalars, "app_arch").unwrap_or_default(),
            cpu_model: string(&self.scalars, "cpu_model"),
            cpu_logical_count: number(&self.scalars, "cpu_logical_count"),
            cpu_physical_core_count: number(&self.scalars, "cpu_physical_core_count"),
            memory_total_bytes: number(&self.scalars, "memory_total_bytes"),
            missing_fields: self
                .missing
                .iter()
                .map(|(key, reason)| (EnvironmentField::from_key(*key), *reason))
                .collect(),
        }
    }

    fn write<T: Into<Value>>(&mut self, key: &'static str, value: Result<T, MissingReason>) {
        match value {
            Ok(value) => {
                self.scalars.insert(key.into(), value.into());
            }
            Err(reason) => {
                self.missing.insert(key, reason);
            }
        }
    }

    fn windows(&mut self, version: Result<&str, MissingReason>, cpu: Result<&str, MissingReason>) {
        #[derive(Deserialize)]
        #[serde(crate = "dsh_prelude::serde")]
        struct Version {
            #[serde(deserialize_with = "required_nullable")]
            major: Option<u64>,
            #[serde(deserialize_with = "required_nullable")]
            minor: Option<u64>,
            #[serde(deserialize_with = "required_nullable")]
            build: Option<String>,
            #[serde(deserialize_with = "required_nullable")]
            revision: Option<u64>,
        }
        #[derive(Deserialize)]
        #[serde(crate = "dsh_prelude::serde")]
        struct Cpu {
            #[serde(deserialize_with = "required_nullable")]
            cores: Option<u64>,
            #[serde(deserialize_with = "required_nullable")]
            architecture: Option<i64>,
        }

        let version = version.and_then(|value| {
            let value: Version =
                serde_json::from_str(value).map_err(|_| MissingReason::InvalidValue)?;
            if value.build.as_deref().is_some_and(|value| !decimal(value)) {
                return Err(MissingReason::InvalidValue);
            }
            Ok(value)
        });
        self.write(
            "os_build",
            version
                .as_ref()
                .map_err(|error| *error)
                .and_then(|value| value.build.as_deref().ok_or(MissingReason::Unavailable)),
        );
        self.write(
            "os_version_full",
            version.and_then(|value| {
                let (Some(major), Some(minor), Some(build), Some(revision)) =
                    (value.major, value.minor, value.build, value.revision)
                else {
                    return Err(MissingReason::Unavailable);
                };
                Ok(format!("{major}.{minor}.{build}.{revision}"))
            }),
        );
        let cpu = cpu.and_then(|value| {
            let value: Vec<Cpu> =
                serde_json::from_str(value).map_err(|_| MissingReason::InvalidValue)?;
            if value.is_empty()
                || value
                    .iter()
                    .any(|cpu| cpu.cores.is_some_and(|count| count == 0))
            {
                return Err(MissingReason::InvalidValue);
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
                    .ok_or(MissingReason::Unavailable)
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
                    return Err(MissingReason::Unavailable);
                }
                match arch {
                    Some(0) => Ok("ia32"),
                    Some(5) => Ok("arm"),
                    Some(9) => Ok("x64"),
                    Some(12) => Ok("arm64"),
                    _ => Err(MissingReason::Unavailable),
                }
            }),
        );
    }

    fn mac(&mut self, version: Result<&str, MissingReason>, cpu: Result<&str, MissingReason>) {
        let version = version.map(lines);
        self.write(
            "os_version_full",
            version
                .as_ref()
                .map_err(|error| *error)
                .and_then(|values| {
                    let product = values.get("ProductVersion").ok_or(MissingReason::InvalidValue)?;
                    let (number, suffix) = product
                        .split_once(' ')
                        .map_or((*product, None), |(number, suffix)| (number, Some(suffix)));
                    let extra = values
                        .get("ProductVersionExtra")
                        .copied()
                        .filter(|extra| !extra.is_empty());
                    if !(2..=3).contains(&number.split('.').count())
                        || !number.split('.').all(decimal)
                        || [suffix, extra].into_iter().flatten().any(|value| {
                            !matches!(value.as_bytes(), [b'(', letter, b')'] if letter.is_ascii_lowercase())
                        })
                        || matches!((suffix, extra), (Some(a), Some(b)) if a != b)
                    {
                        return Err(MissingReason::InvalidValue);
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
                    .ok_or(MissingReason::InvalidValue)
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
                    .ok_or(MissingReason::InvalidValue)
            }),
        );
        self.write(
            "os_arch",
            cpu.and_then(|values| match values.get("hw.optional.arm64").copied() {
                None | Some("0") => Ok("x64"),
                Some("1") => Ok("arm64"),
                _ => Err(MissingReason::InvalidValue),
            }),
        );
    }
}

fn required_nullable<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer)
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
        .trim()
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .map(|line| {
            if let Some(colon) = line.find(':') {
                (line[..colon].trim(), line[colon + 1..].trim())
            } else {
                // JavaScript `slice(0, -1)` on a line without a colon drops its final UTF-16
                // code unit; for the ASCII metadata keys used here, dropping one Unicode scalar
                // is the closest lossless representation of that malformed-line behavior.
                let without_last = line
                    .char_indices()
                    .next_back()
                    .map_or(line, |(index, _)| &line[..index]);
                (without_last.trim(), line.trim())
            }
        })
        .collect()
}

#[derive(Clone, Debug, Default)]
struct LocalSystem {
    release: Option<String>,
    first_cpu_model: Option<String>,
    logical_processors: Option<u64>,
    total_memory: Option<u64>,
}

fn query_args(args: &[&str]) -> Vec<String> {
    args.iter().map(|arg| (*arg).to_owned()).collect()
}

fn node_platform() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "darwin"
    }
    #[cfg(target_os = "windows")]
    {
        "win32"
    }
    #[cfg(target_os = "solaris")]
    {
        "sunos"
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "solaris")))]
    {
        std::env::consts::OS
    }
}

fn node_arch() -> &'static str {
    #[cfg(target_arch = "x86_64")]
    {
        "x64"
    }
    #[cfg(target_arch = "aarch64")]
    {
        "arm64"
    }
    #[cfg(target_arch = "x86")]
    {
        "ia32"
    }
    #[cfg(target_arch = "arm")]
    {
        "arm"
    }
    #[cfg(not(any(
        target_arch = "x86_64",
        target_arch = "aarch64",
        target_arch = "x86",
        target_arch = "arm"
    )))]
    {
        std::env::consts::ARCH
    }
}

#[cfg(target_os = "macos")]
mod macos_native {
    use core::ffi::{c_char, c_int, c_void};
    use std::ffi::CString;

    unsafe extern "C" {
        fn sysctlbyname(
            name: *const c_char,
            oldp: *mut c_void,
            oldlenp: *mut usize,
            newp: *const c_void,
            newlen: usize,
        ) -> c_int;
    }

    fn with_name<T>(name: &str, read: impl FnOnce(*const c_char) -> Option<T>) -> Option<T> {
        let name = CString::new(name).ok()?;
        read(name.as_ptr())
    }

    pub fn string(name: &str) -> Option<String> {
        with_name(name, |name| unsafe {
            let mut length = 0usize;
            if sysctlbyname(name, std::ptr::null_mut(), &mut length, std::ptr::null(), 0) != 0
                || length == 0
            {
                return None;
            }
            let mut bytes = vec![0u8; length];
            if sysctlbyname(
                name,
                bytes.as_mut_ptr().cast(),
                &mut length,
                std::ptr::null(),
                0,
            ) != 0
            {
                return None;
            }
            bytes.truncate(length);
            if bytes.last() == Some(&0) {
                bytes.pop();
            }
            String::from_utf8(bytes).ok()
        })
    }

    pub fn integer(name: &str) -> Option<u64> {
        with_name(name, |name| unsafe {
            let mut length = 0usize;
            if sysctlbyname(name, std::ptr::null_mut(), &mut length, std::ptr::null(), 0) != 0 {
                return None;
            }
            let mut bytes = vec![0u8; length];
            if sysctlbyname(
                name,
                bytes.as_mut_ptr().cast(),
                &mut length,
                std::ptr::null(),
                0,
            ) != 0
            {
                return None;
            }
            match length {
                4 => Some(u64::from(u32::from_ne_bytes(bytes[..4].try_into().ok()?))),
                8 => Some(u64::from_ne_bytes(bytes[..8].try_into().ok()?)),
                _ => None,
            }
        })
    }
}

#[cfg(target_os = "macos")]
async fn local_system(_options: &QueryOptions) -> LocalSystem {
    LocalSystem {
        release: macos_native::string("kern.osrelease"),
        total_memory: macos_native::integer("hw.memsize"),
        logical_processors: macos_native::integer("hw.ncpu"),
        first_cpu_model: macos_native::string("machdep.cpu.brand_string"),
    }
}

#[cfg(target_os = "linux")]
mod linux_memory {
    #[repr(C)]
    struct Sysinfo {
        uptime: isize,
        loads: [usize; 3],
        totalram: usize,
        freeram: usize,
        sharedram: usize,
        bufferram: usize,
        totalswap: usize,
        freeswap: usize,
        procs: u16,
        pad: u16,
        totalhigh: usize,
        freehigh: usize,
        mem_unit: u32,
        trailing: [u8; 64],
    }

    unsafe extern "C" {
        fn sysinfo(info: *mut Sysinfo) -> i32;
    }

    pub fn total_memory() -> Option<u64> {
        // SAFETY: `Sysinfo` is the Linux kernel sysinfo layout with trailing slack. The kernel
        // writes only within the object, and the initialized copy is read after a zero status.
        unsafe {
            let mut info: Sysinfo = std::mem::zeroed();
            if sysinfo(&mut info) != 0 {
                return None;
            }
            u64::try_from(info.totalram)
                .ok()?
                .checked_mul(u64::from(info.mem_unit))
        }
    }
}

#[cfg(target_os = "linux")]
async fn local_system(_options: &QueryOptions) -> LocalSystem {
    let release = std::fs::read_to_string("/proc/sys/kernel/osrelease")
        .ok()
        .map(|release| release.trim_end_matches(['\r', '\n']).to_owned());
    let cpuinfo = std::fs::read_to_string("/proc/cpuinfo").ok();
    let first_cpu_model = cpuinfo.as_deref().and_then(|cpuinfo| {
        cpuinfo.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            matches!(key.trim(), "model name" | "Model" | "cpu").then(|| value.trim().to_owned())
        })
    });
    let logical_processors = cpuinfo.as_deref().map(|cpuinfo| {
        cpuinfo
            .lines()
            .filter(|line| {
                line.split_once(':')
                    .is_some_and(|(key, _)| key.trim() == "processor")
            })
            .count() as u64
    });
    LocalSystem {
        release,
        first_cpu_model,
        logical_processors,
        total_memory: linux_memory::total_memory().or_else(|| {
            std::fs::read_to_string("/proc/meminfo")
                .ok()
                .and_then(|meminfo| {
                    meminfo.lines().find_map(|line| {
                        let rest = line.strip_prefix("MemTotal:")?.trim();
                        let kib = rest.strip_suffix(" kB")?.trim().parse::<u64>().ok()?;
                        kib.checked_mul(1024)
                    })
                })
        }),
    }
}

#[cfg(target_os = "windows")]
mod windows_native {
    use core::ffi::c_void;

    #[repr(C)]
    struct OsVersionInfoExW {
        size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform_id: u32,
        service_pack_string: [u16; 128],
        service_pack_major: u16,
        service_pack_minor: u16,
        suite_mask: u16,
        product_type: u8,
        reserved: u8,
    }

    #[repr(C)]
    struct MemoryStatusEx {
        length: u32,
        memory_load: u32,
        total_phys: u64,
        available_phys: u64,
        total_page_file: u64,
        available_page_file: u64,
        total_virtual: u64,
        available_virtual: u64,
        available_extended_virtual: u64,
    }

    #[repr(C)]
    struct SystemInfo {
        processor_architecture: u16,
        reserved: u16,
        page_size: u32,
        minimum_application_address: *mut c_void,
        maximum_application_address: *mut c_void,
        active_processor_mask: usize,
        number_of_processors: u32,
        processor_type: u32,
        allocation_granularity: u32,
        processor_level: u16,
        processor_revision: u16,
    }

    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn RtlGetVersion(info: *mut OsVersionInfoExW) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalMemoryStatusEx(memory: *mut MemoryStatusEx) -> i32;
        fn GetSystemInfo(info: *mut SystemInfo);
    }

    pub fn release() -> Option<String> {
        // SAFETY: the structure size prefix is set exactly as required by RtlGetVersion.
        unsafe {
            let mut version: OsVersionInfoExW = std::mem::zeroed();
            version.size = std::mem::size_of::<OsVersionInfoExW>() as u32;
            (RtlGetVersion(&mut version) == 0)
                .then(|| format!("{}.{}.{}", version.major, version.minor, version.build))
        }
    }

    pub fn total_memory() -> Option<u64> {
        // SAFETY: the length prefix is initialized and the output object outlives the call.
        unsafe {
            let mut memory: MemoryStatusEx = std::mem::zeroed();
            memory.length = std::mem::size_of::<MemoryStatusEx>() as u32;
            (GlobalMemoryStatusEx(&mut memory) != 0).then_some(memory.total_phys)
        }
    }

    pub fn logical_processors() -> Option<u64> {
        // SAFETY: GetSystemInfo fully initializes this plain output structure.
        unsafe {
            let mut info: SystemInfo = std::mem::zeroed();
            GetSystemInfo(&mut info);
            (info.number_of_processors > 0).then_some(u64::from(info.number_of_processors))
        }
    }

    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    pub fn cpu_model() -> Option<String> {
        #[cfg(target_arch = "x86")]
        use core::arch::x86::__cpuid;
        #[cfg(target_arch = "x86_64")]
        use core::arch::x86_64::__cpuid;

        // SAFETY: CPUID leaves 0x80000002 through 0x80000004 are the architectural brand-string
        // leaves. The register bytes are copied exactly in the specified eax/ebx/ecx/edx order.
        unsafe {
            if __cpuid(0x8000_0000).eax < 0x8000_0004 {
                return None;
            }
            let mut bytes = Vec::with_capacity(48);
            for leaf in 0x8000_0002..=0x8000_0004 {
                let value = __cpuid(leaf);
                for register in [value.eax, value.ebx, value.ecx, value.edx] {
                    bytes.extend_from_slice(&register.to_le_bytes());
                }
            }
            let end = bytes
                .iter()
                .position(|byte| *byte == 0)
                .unwrap_or(bytes.len());
            String::from_utf8(bytes[..end].to_vec())
                .ok()
                .map(|model| model.trim().to_owned())
                .filter(|model| !model.is_empty())
        }
    }

    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
    pub fn cpu_model() -> Option<String> {
        std::env::var("PROCESSOR_IDENTIFIER").ok()
    }
}

#[cfg(target_os = "windows")]
async fn local_system(_options: &QueryOptions) -> LocalSystem {
    LocalSystem {
        release: windows_native::release(),
        first_cpu_model: windows_native::cpu_model(),
        logical_processors: windows_native::logical_processors(),
        total_memory: windows_native::total_memory(),
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
async fn local_system(_options: &QueryOptions) -> LocalSystem {
    LocalSystem::default()
}

const WINDOWS_VERSION_QUERY: &str = r"
$ErrorActionPreference = 'Stop'
$r = Get-Item -LiteralPath 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion'
@{ major = $r.GetValue('CurrentMajorVersionNumber'); minor = $r.GetValue('CurrentMinorVersionNumber'); build = $r.GetValue('CurrentBuildNumber'); revision = $r.GetValue('UBR') } | ConvertTo-Json -Compress
";

const WINDOWS_CPU_QUERY: &str = r"
$ErrorActionPreference = 'Stop'
ConvertTo-Json -Compress -InputObject @(Get-CimInstance -ClassName Win32_Processor -Property NumberOfCores,Architecture | ForEach-Object { @{ cores = $_.NumberOfCores; architecture = $_.Architecture } })
";

fn base64(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut encoded = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let first = u32::from(chunk[0]);
        let second = u32::from(*chunk.get(1).unwrap_or(&0));
        let third = u32::from(*chunk.get(2).unwrap_or(&0));
        let value = (first << 16) | (second << 8) | third;
        encoded.push(DIGITS[((value >> 18) & 63) as usize] as char);
        encoded.push(DIGITS[((value >> 12) & 63) as usize] as char);
        encoded.push(if chunk.len() > 1 {
            DIGITS[((value >> 6) & 63) as usize] as char
        } else {
            '='
        });
        encoded.push(if chunk.len() > 2 {
            DIGITS[(value & 63) as usize] as char
        } else {
            '='
        });
    }
    encoded
}

fn utf16le_base64(script: &str) -> String {
    let bytes = script
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<_>>();
    base64(&bytes)
}

fn powershell_command() -> Option<String> {
    let root = std::env::var("SystemRoot")
        .ok()
        .filter(|root| !root.is_empty())?;
    Some(
        Path::new(&root)
            .join("System32")
            .join("WindowsPowerShell")
            .join("v1.0")
            .join("powershell.exe")
            .to_string_lossy()
            .into_owned(),
    )
}

async fn windows_query(script: &str, options: &QueryOptions) -> Result<String, MissingReason> {
    let Some(command) = powershell_command() else {
        return Err(MissingReason::Unavailable);
    };
    query_environment(
        &command,
        query_args(&[
            "-NoProfile",
            "-NonInteractive",
            "-EncodedCommand",
            &utf16le_base64(script),
        ]),
        options.clone(),
    )
    .await
    .into_result()
}

async fn windows_queries(
    options: &QueryOptions,
) -> (Result<String, MissingReason>, Result<String, MissingReason>) {
    let version = windows_query(WINDOWS_VERSION_QUERY, options);
    let cpu = windows_query(WINDOWS_CPU_QUERY, options);
    join(version, cpu).await
}

async fn mac_queries(
    options: &QueryOptions,
) -> (Result<String, MissingReason>, Result<String, MissingReason>) {
    let version = query_environment("/usr/bin/sw_vers", Vec::new(), options.clone());
    let cpu = query_environment(
        "/usr/sbin/sysctl",
        query_args(&["-i", "hw.physicalcpu", "hw.optional.arm64"]),
        options.clone(),
    );
    let (version, cpu) = join(version, cpu).await;
    (version.into_result(), cpu.into_result())
}

/// Collect only approved metadata; a failed source leaves its dependent fields missing.
///
/// Concurrent platform queries share the supplied owner cancellation signal. The result is
/// intentionally infallible: every failure is represented in `missing_fields` rather than as a
/// raw command error or private command output.
pub async fn collect_environment_projection(options: QueryOptions) -> Environment {
    let host_platform = node_platform();
    match host_platform {
        "win32" => {
            let local = local_system(&options);
            let queries = windows_queries(&options);
            let (local, (version, cpu)) = join(local, queries).await;
            Environment::project(SystemData {
                release: local.release,
                app_arch: node_arch().to_owned(),
                first_cpu_model: local.first_cpu_model,
                logical_processors: local.logical_processors,
                total_memory: local.total_memory,
                platform: PlatformData::Windows { version, cpu },
            })
        }
        "darwin" => {
            let local = local_system(&options);
            let queries = mac_queries(&options);
            let (local, (version, cpu)) = join(local, queries).await;
            Environment::project(SystemData {
                release: local.release,
                app_arch: node_arch().to_owned(),
                first_cpu_model: local.first_cpu_model,
                logical_processors: local.logical_processors,
                total_memory: local.total_memory,
                platform: PlatformData::Mac { version, cpu },
            })
        }
        platform => {
            let local = local_system(&options).await;
            Environment::project(SystemData {
                release: local.release,
                app_arch: node_arch().to_owned(),
                first_cpu_model: local.first_cpu_model,
                logical_processors: local.logical_processors,
                total_memory: local.total_memory,
                platform: PlatformData::Other(platform.to_owned()),
            })
        }
    }
}

/// Collect only approved metadata in the source package's structured result shape.
pub async fn collect_environment(options: QueryOptions) -> EnvironmentAttributes {
    collect_environment_projection(options)
        .await
        .structured_attributes()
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

    #[test]
    fn windows_fixture_matches_the_oracle_attributes_exactly() {
        let attributes = Environment::project(data(PlatformData::Windows {
            version: Ok(r#"{"major":10,"minor":0,"build":"26300","revision":9457}"#.into()),
            cpu: Ok(r#"[{"cores":8,"architecture":9},{"cores":6,"architecture":9}]"#.into()),
        }))
        .structured_attributes();
        assert_eq!(attributes.os_name, "windows");
        assert_eq!(attributes.os_version.as_deref(), Some("win32 24.0.0"));
        assert_eq!(
            attributes.os_version_full.as_deref(),
            Some("10.0.26300.9457")
        );
        assert_eq!(attributes.os_build.as_deref(), Some("26300"));
        assert_eq!(attributes.os_arch.as_deref(), Some("x64"));
        assert_eq!(attributes.cpu_physical_core_count, Some(14));
        assert!(attributes.missing_fields.is_empty());
    }

    #[test]
    fn windows_missing_revision_does_not_invent_zero_or_discard_build() {
        let attributes = Environment::project(data(PlatformData::Windows {
            version: Ok(r#"{"major":10,"minor":0,"build":"26300","revision":null}"#.into()),
            cpu: Ok(r#"[{"cores":8,"architecture":12}]"#.into()),
        }))
        .structured_attributes();
        assert_eq!(attributes.os_build.as_deref(), Some("26300"));
        assert_eq!(attributes.os_version_full, None);
        assert_eq!(attributes.os_arch.as_deref(), Some("arm64"));
        assert_eq!(
            attributes
                .missing_fields
                .get(&EnvironmentField::OsVersionFull),
            Some(&MissingReason::Unavailable)
        );
    }

    #[test]
    fn mac_conflicting_response_suffixes_are_invalid_without_discarding_build() {
        let attributes = Environment::project(data(PlatformData::Mac {
            version: Ok(
                "ProductVersion: 13.4.1 (a)\nProductVersionExtra: (b)\nBuildVersion: 22F82\n"
                    .into(),
            ),
            cpu: Ok("hw.physicalcpu: 8\nhw.optional.arm64: 1\n".into()),
        }))
        .structured_attributes();
        assert_eq!(attributes.os_version_full, None);
        assert_eq!(attributes.os_build.as_deref(), Some("22F82"));
        assert_eq!(
            attributes
                .missing_fields
                .get(&EnvironmentField::OsVersionFull),
            Some(&MissingReason::InvalidValue)
        );
    }

    #[test]
    fn telemetry_missing_fields_use_the_sorted_scalar_and_empty_maps_are_omitted() {
        let mut attributes =
            Environment::project(data(PlatformData::Other("linux".into()))).structured_attributes();
        assert!(
            !attributes
                .telemetry_attributes()
                .contains_key("missing_fields")
        );
        attributes
            .missing_fields
            .insert(EnvironmentField::OsVersionFull, MissingReason::Timeout);
        attributes.missing_fields.insert(
            EnvironmentField::CpuPhysicalCoreCount,
            MissingReason::QueryFailed,
        );
        assert_eq!(
            attributes.telemetry_attributes()["missing_fields"],
            json!("cpu_physical_core_count=query-failed,os_version_full=timeout")
        );
    }

    #[test]
    fn malformed_mac_lines_reproduce_the_typescript_map_even_when_they_overwrite_keys() {
        let attributes = Environment::project(data(PlatformData::Mac {
            version: Ok("ProductVersion: 15.1\nProductVersionX\nBuildVersion: 24A348".into()),
            cpu: Ok("hw.physicalcpu: 8\nhw.optional.arm64: 1".into()),
        }))
        .structured_attributes();
        assert_eq!(
            attributes
                .missing_fields
                .get(&EnvironmentField::OsVersionFull),
            Some(&MissingReason::InvalidValue)
        );
        assert_eq!(attributes.os_build.as_deref(), Some("24A348"));
    }

    #[test]
    fn windows_requires_present_nullable_fields_instead_of_treating_absence_as_null() {
        let environment = Environment::project(data(PlatformData::Windows {
            version: Ok(r#"{"major":10,"minor":0,"revision":9457}"#.into()),
            cpu: Ok(r#"[{"cores":8}]"#.into()),
        }))
        .attributes();
        assert_eq!(
            environment["missing_fields"],
            json!(
                "cpu_physical_core_count=invalid-value,os_arch=invalid-value,os_build=invalid-value,os_version_full=invalid-value"
            )
        );
    }

    #[test]
    fn empty_kernel_release_still_forms_the_legacy_release_string() {
        let environment = Environment::project(SystemData {
            release: Some(String::new()),
            ..data(PlatformData::Other("linux".into()))
        });
        assert_eq!(environment.attributes()["os_version"], json!("linux "));
    }

    #[test]
    fn utf16le_base64_uses_standard_alphabet_and_padding() {
        assert_eq!(utf16le_base64("A"), "QQA=");
        assert_eq!(base64(b"abc"), "YWJj");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn native_macos_collection_populates_approved_fields() {
        let environment = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(collect_environment(QueryOptions::default()));
        assert_eq!(environment.os_name, "macos");
        assert!(environment.os_version.is_some());
        assert!(environment.cpu_model.is_some());
        assert!(environment.memory_total_bytes.is_some());
    }
}
