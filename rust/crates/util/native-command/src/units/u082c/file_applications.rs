//! Native file associations queried from the desktop that owns the path.

use std::collections::HashMap;

use dsh_prelude::serde_json::Value;

use super::file_applications_linux::linux_file_applications;
use super::file_applications_windows::windows_file_applications;
use super::path_opener::{
    NativeFileManager, PathOpenerInternals, environment, native_file_manager, platform_of, runner,
    trim_trailing_crlf,
};
use super::runner::{NativeCommandError, NativeCommandSignal, WindowVisibility};
use super::types::{NativeFileApplication, parse_native_file_applications};

/// AppKit runs inside the system JXA host; paths arrive as argv, never executable source.
pub(crate) const MAC_APPLICATIONS: &str = r#####"
ObjC.import('AppKit');
function run(argv) {
  var workspace = $.NSWorkspace.sharedWorkspace;
  var file = $.NSURL.fileURLWithPath(argv[0]);
  var preferred = workspace.URLForApplicationToOpenURL(file);
  var preferredPath = preferred.isNil() ? null : ObjC.unwrap(preferred.path);
  var urls = workspace.URLsForApplicationsToOpenURL(file);
  var apps = [];
  for (var i = 0; i < urls.count; i++) {
    var url = urls.objectAtIndex(i);
    var path = ObjC.unwrap(url.path);
    var image = null;
    if (argv[1] === 'icons') {
      var icon = workspace.iconForFile(path);
      var thumbnail = $.NSImage.alloc.initWithSize($.NSMakeSize(32, 32));
      thumbnail.lockFocus;
      icon.drawInRectFromRectOperationFraction($.NSMakeRect(0, 0, 32, 32), $.NSZeroRect, $.NSCompositingOperationSourceOver, 1);
      thumbnail.unlockFocus;
      var bitmap = $.NSBitmapImageRep.imageRepWithData(thumbnail.TIFFRepresentation);
      var png = bitmap.representationUsingTypeProperties($.NSBitmapImageFileTypePNG, $({}));
      image = png.isNil() ? null : 'data:image/png;base64,' + ObjC.unwrap(png.base64EncodedStringWithOptions(0));
    }
    var bundle = $.NSBundle.bundleWithURL(url);
    var bundleId = bundle.isNil() || bundle.bundleIdentifier.isNil() ? null : ObjC.unwrap(bundle.bundleIdentifier);
    var version = bundle.isNil() ? null : bundle.objectForInfoDictionaryKey('CFBundleShortVersionString');
    apps.push({
      id: path,
      name: ObjC.unwrap($.NSFileManager.defaultManager.displayNameAtPath(path)),
      default: path === preferredPath,
      icon: image,
      bundle: bundleId,
      version: version === null || version.isNil() ? null : String(ObjC.unwrap(version))
    });
  }
  return JSON.stringify(apps);
}"#####;

/// One validated macOS handler with grouping metadata the display query strips.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MacApplication {
    pub id: String,
    pub name: String,
    pub default: bool,
    pub icon: Option<String>,
    pub bundle: Option<String>,
    pub version: Option<String>,
}

fn invalid_entry() -> NativeCommandError {
    NativeCommandError::invalid("Invalid native application entry")
}

/// Validate one optional string field of a macOS entry; missing fields, null,
/// and empty strings read as null.
fn mac_field(
    object: &dsh_prelude::serde_json::Map<String, Value>,
    name: &str,
) -> Result<Option<String>, NativeCommandError> {
    let Some(value) = object.get(name) else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let Some(text) = value.as_str() else {
        return Err(invalid_entry());
    };
    Ok((!text.is_empty()).then(|| text.to_string()))
}

/// Validate every entry of the decoded macOS query output, base fields and
/// grouping metadata alike.
pub(crate) fn parse_mac_applications(
    value: &Value,
) -> Result<Vec<MacApplication>, NativeCommandError> {
    let Value::Array(entries) = value else {
        return Err(NativeCommandError::invalid(
            "Invalid native application list",
        ));
    };
    let mut applications = Vec::with_capacity(entries.len());
    for entry in entries {
        let Value::Object(object) = entry else {
            return Err(invalid_entry());
        };
        let bundle = mac_field(object, "bundle")?;
        let version = mac_field(object, "version")?;
        let base = parse_native_file_applications(&Value::Array(vec![entry.clone()]))?
            .into_iter()
            .next()
            .ok_or_else(invalid_entry)?;
        applications.push(MacApplication {
            id: base.id,
            name: base.name,
            default: base.default,
            icon: base.icon,
            bundle,
            version,
        });
    }
    Ok(applications)
}

fn js_number_or_zero(text: Option<&str>) -> f64 {
    let Some(text) = text else {
        return 0.0;
    };
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return 0.0;
    }
    let (sign, unsigned) = if let Some(rest) = trimmed.strip_prefix('-') {
        (-1.0, rest)
    } else if let Some(rest) = trimmed.strip_prefix('+') {
        (1.0, rest)
    } else {
        (1.0, trimmed)
    };
    let parsed = if unsigned == "Infinity" {
        f64::INFINITY
    } else if let Some(hex) = unsigned
        .strip_prefix("0x")
        .or_else(|| unsigned.strip_prefix("0X"))
    {
        u64::from_str_radix(hex, 16)
            .map(|value| value as f64)
            .unwrap_or(f64::NAN)
    } else if let Some(binary) = unsigned
        .strip_prefix("0b")
        .or_else(|| unsigned.strip_prefix("0B"))
    {
        u64::from_str_radix(binary, 2)
            .map(|value| value as f64)
            .unwrap_or(f64::NAN)
    } else if let Some(octal) = unsigned
        .strip_prefix("0o")
        .or_else(|| unsigned.strip_prefix("0O"))
    {
        u64::from_str_radix(octal, 8)
            .map(|value| value as f64)
            .unwrap_or(f64::NAN)
    } else {
        let parsed = trimmed.parse::<f64>().unwrap_or(f64::NAN);
        return if parsed.is_nan() { 0.0 } else { parsed };
    };
    let parsed = parsed * sign;
    if parsed.is_nan() { 0.0 } else { parsed }
}

/// Order two dotted version strings numerically; non-numeric segments count as
/// 0, and a missing version sorts lowest.
fn compare_versions(left: Option<&str>, right: Option<&str>) -> f64 {
    match (left, right) {
        (None, None) => return 0.0,
        (None, Some(_)) => return -1.0,
        (Some(_), None) => return 1.0,
        (Some(left), Some(right)) => {
            let a: Vec<&str> = left.split('.').collect();
            let b: Vec<&str> = right.split('.').collect();
            for index in 0..a.len().max(b.len()) {
                let difference = js_number_or_zero(a.get(index).copied())
                    - js_number_or_zero(b.get(index).copied());
                if difference != 0.0 {
                    return difference;
                }
            }
            0.0
        }
    }
}

impl From<MacApplication> for NativeFileApplication {
    fn from(application: MacApplication) -> Self {
        Self {
            id: application.id,
            name: application.name,
            default: application.default,
            icon: application.icon,
        }
    }
}

/// Collapse duplicate registrations of the same application for display while
/// keeping the group's first position.
pub(crate) fn dedupe_mac_applications(
    applications: Vec<MacApplication>,
) -> Vec<NativeFileApplication> {
    let mut order: Vec<MacApplication> = Vec::new();
    let mut groups: HashMap<String, usize> = HashMap::new();
    for application in applications {
        let Some(bundle) = application.bundle.clone() else {
            order.push(application);
            continue;
        };
        let key = format!("{bundle}\0{}", application.name);
        let Some(index) = groups.get(&key).copied() else {
            groups.insert(key, order.len());
            order.push(application);
            continue;
        };
        let held = &order[index];
        if held.default {
            continue;
        }
        if application.default
            || compare_versions(application.version.as_deref(), held.version.as_deref()) > 0.0
        {
            order[index] = application;
        }
    }
    order.into_iter().map(NativeFileApplication::from).collect()
}

struct DesktopTarget {
    platform: String,
    path: String,
}

/// Resolve the desktop that owns the file, including Windows applications
/// reached from WSL.
async fn desktop_target(
    path: &str,
    signal: &NativeCommandSignal,
    internals: &PathOpenerInternals,
) -> Result<DesktopTarget, NativeCommandError> {
    signal.throw_if_aborted()?;
    let platform = platform_of(internals);
    if platform == "linux" && native_file_manager(internals) == Some(NativeFileManager::Explorer) {
        let translated = runner(internals)
            .run(
                "wslpath",
                &["-w".to_string(), path.to_string()],
                signal,
                WindowVisibility::Hidden,
            )
            .await?;
        signal.throw_if_aborted()?;
        let windows_path = trim_trailing_crlf(&translated.stdout);
        if windows_path.is_empty() {
            return Err(NativeCommandError::invalid(
                "wslpath returned no Windows path",
            ));
        }
        return Ok(DesktopTarget {
            platform: "win32".to_string(),
            path: windows_path.to_string(),
        });
    }
    Ok(DesktopTarget {
        platform,
        path: path.to_string(),
    })
}

fn parse_json(stdout: &str) -> Result<Value, NativeCommandError> {
    dsh_prelude::serde_json::from_str(stdout).map_err(|error| {
        NativeCommandError::invalid(format!("Invalid native application output: {error}"))
    })
}

/// Query handler metadata; display queries render macOS icons and collapse
/// duplicate copies, launch validation keeps every registered copy.
async fn query_file_applications(
    path: &str,
    signal: &NativeCommandSignal,
    internals: &PathOpenerInternals,
    display: bool,
) -> Result<Vec<NativeFileApplication>, NativeCommandError> {
    signal.throw_if_aborted()?;
    let target = desktop_target(path, signal, internals).await?;
    let run = runner(internals);
    if target.platform == "linux" {
        return linux_file_applications(path, signal, run, &environment(internals)).await;
    }
    if target.platform == "darwin" {
        let output = run
            .run(
                "osascript",
                &[
                    "-l".to_string(),
                    "JavaScript".to_string(),
                    "-e".to_string(),
                    MAC_APPLICATIONS.to_string(),
                    target.path,
                    if display {
                        "icons".to_string()
                    } else {
                        "handlers".to_string()
                    },
                ],
                signal,
                WindowVisibility::Hidden,
            )
            .await?;
        let parsed = parse_json(&output.stdout)?;
        let applications = parse_mac_applications(&parsed)?;
        return Ok(if display {
            dedupe_mac_applications(applications)
        } else {
            applications
                .into_iter()
                .map(NativeFileApplication::from)
                .collect()
        });
    }
    if target.platform != "win32" {
        return Ok(Vec::new());
    }
    let stdout = windows_file_applications(&target.path, None, signal, run).await?;
    parse_native_file_applications(&parse_json(&stdout)?)
}

/// List registered handlers in OS preference order, including the current
/// default and application icons.
pub async fn native_file_applications(
    path: &str,
    signal: &NativeCommandSignal,
    internals: &PathOpenerInternals,
) -> Result<Vec<NativeFileApplication>, NativeCommandError> {
    query_file_applications(path, signal, internals, true).await
}

/// Open a file in a currently registered handler; stale or arbitrary
/// application identifiers are rejected.
pub async fn open_native_file_application(
    path: &str,
    application: &str,
    signal: &NativeCommandSignal,
    internals: &PathOpenerInternals,
) -> Result<(), NativeCommandError> {
    let target = desktop_target(path, signal, internals).await?;
    let run = runner(internals);
    if target.platform == "win32" {
        windows_file_applications(&target.path, Some(application), signal, run).await?;
        return Ok(());
    }
    let applications = query_file_applications(path, signal, internals, false).await?;
    if !applications
        .iter()
        .any(|candidate| candidate.id == application)
    {
        return Err(NativeCommandError::invalid(
            "Application is not registered for this file",
        ));
    }
    if target.platform == "linux" {
        run.run(
            "gio",
            &[
                "launch".to_string(),
                application.to_string(),
                path.to_string(),
            ],
            signal,
            WindowVisibility::Hidden,
        )
        .await?;
    } else {
        run.run(
            "open",
            &["-a".to_string(), application.to_string(), path.to_string()],
            signal,
            WindowVisibility::Hidden,
        )
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use dsh_prelude::serde_json::json;

    use super::*;

    #[test]
    fn compares_dotted_versions_like_javascript() {
        assert_eq!(compare_versions(Some("1.0"), Some("1.0.0")), 0.0);
        assert!(compare_versions(Some("2.25.16"), Some("2.18.12")) > 0.0);
        assert!(compare_versions(None, Some("0.1")) < 0.0);
        assert!(compare_versions(Some("0.1"), None) > 0.0);
    }

    #[test]
    fn collapses_mac_copies_to_default_or_newest() {
        let value = json!([
            {"id":"/Applications/Quark.app","name":"夸克","default":true,"icon":null,"bundle":"com.quark","version":"7.1.5"},
            {"id":"/Applications/Doubao.app","name":"豆包","default":false,"icon":null,"bundle":"com.doubao","version":"2.18.12"},
            {"id":"/updates/Quark.app","name":"夸克","default":false,"icon":null,"bundle":"com.quark","version":"9.9"},
            {"id":"/versions/Doubao.app","name":"豆包","default":false,"icon":null,"bundle":"com.doubao","version":"2.25.16"}
        ]);
        let applications = parse_mac_applications(&value).unwrap();
        let shown = dedupe_mac_applications(applications);
        assert_eq!(shown[0].id, "/Applications/Quark.app");
        assert_eq!(shown[1].id, "/versions/Doubao.app");
    }
}
