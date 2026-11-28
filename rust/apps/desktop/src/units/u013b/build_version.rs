//! Resolve and validate the version one Desktop build publishes.

use std::collections::HashMap;

use semver::Version;

pub const DESKTOP_BUILD_VERSION_ENV: &str = "DSH_DESKTOP_BUILD_VERSION";
const STABLE_TEST_FIELD: &str = "test";

fn parse_version(version: &str, label: &str) -> Result<Version, String> {
    let parsed = Version::parse(version)
        .map_err(|_| format!("desktop build version: {label} {version} is not a version"))?;
    if !parsed.build.is_empty() {
        return Err(format!(
            "desktop build version: {label} {version} cannot carry build metadata"
        ));
    }
    Ok(parsed)
}

fn required_fields(product: &Version) -> Vec<String> {
    if product.pre.is_empty() {
        vec![STABLE_TEST_FIELD.into()]
    } else {
        product.pre.split('.').map(str::to_string).collect()
    }
}

fn same_main(left: &Version, right: &Version) -> bool {
    (left.major, left.minor, left.patch) == (right.major, right.minor, right.patch)
}

/// Validate a build version against the product version it extends.
pub fn validate_desktop_build_version(
    build_version: &str,
    product_version: &str,
) -> Result<String, String> {
    let build = parse_version(build_version, "build version")?;
    let product = parse_version(product_version, "product version")?;
    if build == product {
        return Ok(build.to_string());
    }
    if !same_main(&build, &product) {
        return Err(format!(
            "desktop build version: {build_version} must extend product version {product_version}"
        ));
    }
    let required = required_fields(&product);
    let actual: Vec<String> = build.pre.split('.').map(str::to_string).collect();
    let extends =
        actual.len() > required.len() && required.iter().zip(&actual).all(|(a, b)| a == b);
    if !extends {
        return Err(format!(
            "desktop build version: {build_version} must extend {product_version} as {}<date>.<sequence> or {}<date>.<run>.<attempt>",
            desktop_build_version_prefix(product_version)?,
            desktop_build_version_prefix(product_version)?
        ));
    }
    Ok(build.to_string())
}

/// Resolve the version a build publishes.
pub fn resolve_desktop_build_version(
    environment: &HashMap<String, String>,
    product_version: &str,
) -> Result<String, String> {
    let build = environment
        .get(DESKTOP_BUILD_VERSION_ENV)
        .map(|v| v.trim())
        .unwrap_or("");
    if build.is_empty() {
        Ok(product_version.to_string())
    } else {
        validate_desktop_build_version(build, product_version)
    }
}

/// Everything a build version carries before its date, including the trailing separator.
pub fn desktop_build_version_prefix(product_version: &str) -> Result<String, String> {
    let product = parse_version(product_version, "product version")?;
    let release = format!("{}.{}.{}", product.major, product.minor, product.patch);
    Ok(format!(
        "{release}-{}.",
        required_fields(&product).join(".")
    ))
}

/// Format a date segment in the build host's local calendar date. The caller supplies
/// year/month/day so the function itself is deterministic and platform neutral.
pub fn desktop_build_date_segment(year: i32, month: u32, day: u32) -> String {
    format!("{year:04}{month:02}{day:02}")
}

/// Read sequence numbers already used for one product version/date prefix.
pub fn build_sequence_numbers<'a>(
    versions: impl IntoIterator<Item = &'a str>,
    prefix: &str,
) -> Vec<u64> {
    versions
        .into_iter()
        .filter_map(|version| version.strip_prefix(prefix))
        .filter(|index| !index.is_empty() && index.bytes().all(|b| b.is_ascii_digit()))
        .filter_map(|index| index.parse().ok())
        .collect()
}

/// Extract artifact versions using the exact electron-builder filename grammar.
pub fn artifact_version(name: &str) -> Option<&str> {
    let prefix = "deepseek-harness-";
    let start = name.rfind(prefix)? + prefix.len();
    if start != prefix.len() && !name[..start - prefix.len()].ends_with('/') {
        return None;
    }
    let tail = &name[start..];
    let end = tail
        .find("-mac-arm64")
        .or_else(|| tail.find("-mac-x64"))
        .or_else(|| tail.find("-win-arm64"))
        .or_else(|| tail.find("-win-x64"))?;
    let version = &tail[..end];
    let suffix = &tail[end..];
    let platform = ["-mac-arm64", "-mac-x64", "-win-arm64", "-win-x64"]
        .into_iter()
        .find_map(|platform| suffix.strip_prefix(platform))?;
    let extension = ["-unsigned", "-unnotarized", ""]
        .into_iter()
        .find_map(|marker| platform.strip_prefix(marker))?;
    if matches!(extension, ".exe" | ".dmg" | ".zip") && Version::parse(version).is_ok() {
        Some(version)
    } else {
        None
    }
}

/// Choose the next sequence after already-taken versions.
pub fn suggest_desktop_build_version_from_taken(
    product_version: &str,
    date: &str,
    taken: &[String],
) -> Result<String, String> {
    let prefix = format!(
        "{}{}.",
        desktop_build_version_prefix(product_version)?,
        date
    );
    let used = build_sequence_numbers(taken.iter().map(String::as_str), &prefix);
    let next = used.iter().max().copied().unwrap_or(0) + 1;
    validate_desktop_build_version(&format!("{prefix}{next}"), product_version)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_stable_and_prerelease_extensions() {
        assert_eq!(
            desktop_build_version_prefix("0.1.6").unwrap(),
            "0.1.6-test."
        );
        assert_eq!(
            desktop_build_version_prefix("0.1.6-alpha.1").unwrap(),
            "0.1.6-alpha.1."
        );
        assert!(validate_desktop_build_version("0.1.6-test.20260916.1", "0.1.6").is_ok());
        assert!(
            validate_desktop_build_version("0.1.6-alpha.1.20260916.1", "0.1.6-alpha.1").is_ok()
        );
        assert!(validate_desktop_build_version("0.1.7-test.20260916.1", "0.1.6").is_err());
        assert!(validate_desktop_build_version("0.1.6+meta", "0.1.6").is_err());
    }

    #[test]
    fn artifact_names_and_next_sequence() {
        assert_eq!(
            artifact_version("deepseek-harness-0.1.6-test.20260916.2-win-x64-unsigned.exe"),
            Some("0.1.6-test.20260916.2")
        );
        assert_eq!(
            artifact_version("deepseek-harness-0.1.6-alpha.1.20260916.2-mac-arm64.zip"),
            Some("0.1.6-alpha.1.20260916.2")
        );
        let taken = vec![
            "0.1.6-test.20260916.1".to_string(),
            "0.1.6-test.20260916.7".to_string(),
        ];
        assert_eq!(
            suggest_desktop_build_version_from_taken("0.1.6", "20260916", &taken).unwrap(),
            "0.1.6-test.20260916.8"
        );
    }
}
