//! Local machine description sent with the Desktop feedback questionnaire.

/// Inputs are supplied in the same order as Node's `process`/`os` sources.
/// Empty optional values are omitted; this function is pure so platform tests
/// can verify exact formatting without exposing host data in fixtures.
pub fn format_device_info(
    platform: &str,
    os: Option<&str>,
    app_arch: &str,
    cpu: Option<&str>,
    memory_bytes: Option<u64>,
) -> String {
    let mut fields = vec![format!("platform={platform}")];
    collect(&mut fields, "os", os);
    fields.push(format!("app_arch={app_arch}"));
    collect(&mut fields, "cpu", cpu);
    let memory = memory_bytes.map(|bytes| format!("{:.1}", bytes as f64 / 1024_f64.powi(3)));
    collect(&mut fields, "memory_gib", memory.as_deref());
    fields.join("; ")
}

fn collect(fields: &mut Vec<String>, name: &str, value: Option<&str>) {
    if let Some(value) = value.filter(|value| !value.is_empty()) {
        fields.push(format!("{name}={value}"));
    }
}

/// Read the host description using `sysinfo`. Fields whose source is unsupported
/// or empty are omitted independently, matching `readDeviceInfo` in the oracle.
pub fn read_device_info() -> String {
    let platform = match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    };
    let os = sysinfo::System::os_version();
    let mut system = sysinfo::System::new();
    system.refresh_cpu_list(sysinfo::CpuRefreshKind::everything());
    let cpu = system.cpus().first().map(|cpu| cpu.brand().to_string());
    system.refresh_memory();
    format_device_info(
        platform,
        os.as_deref(),
        std::env::consts::ARCH,
        cpu.as_deref(),
        Some(system.total_memory()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_field_order_and_omissions() {
        assert_eq!(
            format_device_info(
                "darwin",
                Some("15.1"),
                "arm64",
                Some("Apple M4"),
                Some(16 << 30)
            ),
            "platform=darwin; os=15.1; app_arch=arm64; cpu=Apple M4; memory_gib=16.0"
        );
        assert_eq!(
            format_device_info("win32", None, "x64", Some(""), None),
            "platform=win32; app_arch=x64"
        );
    }
}
