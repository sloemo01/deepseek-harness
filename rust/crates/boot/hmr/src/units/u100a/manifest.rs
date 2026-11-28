//! Package manifest reading with Node's validation semantics, ported from
//! `readPackageConfigFromDisk` in `packages/boot/hmr/src/package-manifest.ts`.
//!
//! The TypeScript module also hooks Node's native resolver caches; that
//! machinery has no Rust analog because the native runtime owns its own
//! module resolution. This is the portable kernel: how one `package.json`
//! read from disk becomes the fields a resolver consumes, including every
//! rejection Node reports as `ERR_INVALID_PACKAGE_CONFIG`.

use dsh_prelude::serde_json::{self, Value};
use std::{fs, io, path::Path};

/// Package fields a resolver consumes; `exports` and `imports` hold JSON values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageConfig {
    pub name: Option<String>,
    pub main: Option<String>,
    pub module_type: String,
    pub exports: Option<Value>,
    pub imports: Option<Value>,
}

/// The serialized fields of the native modules binding's package tuple:
/// name, main, type, imports, exports, and the manifest path. Structured
/// `exports`/`imports` values serialize as their JSON text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageTuple {
    pub name: Option<String>,
    pub main: Option<String>,
    pub module_type: String,
    pub imports: Option<String>,
    pub exports: Option<String>,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Configuration {
    pub data: PackageConfig,
    pub serialized: PackageTuple,
}

/// Import details used only when reporting invalid package configuration.
#[derive(Debug, Clone)]
pub struct ImportContext<'a> {
    pub base: &'a str,
    pub specifier: Option<&'a str>,
}

/// `ERR_INVALID_PACKAGE_CONFIG`: the manifest exists but cannot be consumed.
#[derive(Debug)]
pub struct InvalidPackageConfig {
    message: String,
}

impl InvalidPackageConfig {
    pub fn code(&self) -> &'static str {
        "ERR_INVALID_PACKAGE_CONFIG"
    }
}

impl std::fmt::Display for InvalidPackageConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for InvalidPackageConfig {}

/// `fileURLToPath` for the report: `file:` URLs become their percent-decoded
/// path; every other base keeps its spelling.
fn file_url_to_path_display(base: &str) -> String {
    let Some(rest) = base.strip_prefix("file:") else {
        return base.to_owned();
    };
    let path = rest
        .strip_prefix("//")
        .map(|authority| {
            // An empty or `localhost` host leaves the absolute path.
            match authority.find('/') {
                Some(slash) => &authority[slash..],
                None => authority,
            }
        })
        .unwrap_or(rest);
    let mut decoded = Vec::with_capacity(path.len());
    let bytes = path.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let Ok(value) = u8::from_str_radix(&path[index + 1..index + 3], 16)
        {
            decoded.push(value);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

fn invalid_package_config(path: &Path, context: Option<&ImportContext>) -> InvalidPackageConfig {
    // Node's native reader throws a plain Error carrying only this code and message.
    let importing = match context {
        None => String::new(),
        Some(context) => {
            let base = file_url_to_path_display(context.base);
            format!(
                " while importing \"{}\" from {base}",
                context.specifier.unwrap_or("")
            )
        }
    };
    InvalidPackageConfig {
        message: format!("Invalid package config {}{importing}.", path.display()),
    }
}

/// A string-or-object field stays; everything else, including `null` and
/// arrays, drops out — except arrays, which are objects in the source
/// semantics and therefore stay.
fn normalize_field(value: Option<&Value>) -> Option<Value> {
    match value {
        Some(Value::String(_)) | Some(Value::Object(_)) | Some(Value::Array(_)) => value.cloned(),
        _ => None,
    }
}

fn serialize_field(value: Option<&Value>) -> Option<String> {
    match value {
        None => None,
        Some(Value::String(text)) => Some(text.clone()),
        Some(value) => serde_json::to_string(value).ok(),
    }
}

/// Read and validate one manifest the way Node's package reader does.
///
/// A missing or unreadable file is absent configuration (`Ok(None)`), not an
/// error. A present but invalid file — invalid UTF-8, unparseable JSON, a
/// non-object document, or wrongly typed `name`/`type` fields — is
/// `ERR_INVALID_PACKAGE_CONFIG`, matching the native reader. Rust strings are
/// always well-formed Unicode and the JSON parser rejects lone surrogates, so
/// the source's `isWellFormed` checks fold into the parse failure.
pub fn read_package_config(
    path: &Path,
    context: Option<&ImportContext>,
) -> Result<Option<Configuration>, InvalidPackageConfig> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Ok(None),
    };
    let invalid = || invalid_package_config(path, context);
    // `isUtf8` rejects overlong encodings and lone surrogates exactly like Rust.
    let Ok(source) = String::from_utf8(bytes) else {
        return Err(invalid());
    };
    let stripped = source.strip_prefix('\u{feff}').unwrap_or(&source);
    let parsed: Value = match serde_json::from_str(stripped) {
        Ok(parsed) => parsed,
        Err(_) => return Err(invalid()),
    };
    let Value::Object(fields) = parsed else {
        return Err(invalid());
    };
    for key in ["name", "type"] {
        if let Some(value) = fields.get(key)
            && !value.is_string()
        {
            return Err(invalid());
        }
    }
    let module_type = match fields.get("type").and_then(Value::as_str) {
        Some("module") => "module",
        Some("commonjs") => "commonjs",
        _ => "none",
    };
    let data = PackageConfig {
        name: fields
            .get("name")
            .and_then(Value::as_str)
            .map(str::to_owned),
        main: fields
            .get("main")
            .and_then(Value::as_str)
            .map(str::to_owned),
        module_type: module_type.to_owned(),
        exports: normalize_field(fields.get("exports")),
        imports: normalize_field(fields.get("imports")),
    };
    let serialized = PackageTuple {
        name: data.name.clone(),
        main: data.main.clone(),
        module_type: data.module_type.clone(),
        imports: serialize_field(data.imports.as_ref()),
        exports: serialize_field(data.exports.as_ref()),
        path: path.to_string_lossy().into_owned(),
    };
    Ok(Some(Configuration { data, serialized }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn write(directory: &Path, contents: &str) -> PathBuf {
        let path = directory.join("package.json");
        fs::write(&path, contents).unwrap();
        path
    }

    #[test]
    fn missing_manifest_is_absent_configuration() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("package.json");
        assert_eq!(read_package_config(&path, None).unwrap(), None);
    }

    #[test]
    fn valid_manifest_reads_consumed_fields() {
        let directory = tempfile::tempdir().unwrap();
        let path = write(
            directory.path(),
            r##"{"name":"pkg","main":"./a.js","type":"module","exports":{".":"./a.js"},"imports":"#x"}"##,
        );
        let config = read_package_config(&path, None).unwrap().unwrap();
        assert_eq!(config.data.name.as_deref(), Some("pkg"));
        assert_eq!(config.data.main.as_deref(), Some("./a.js"));
        assert_eq!(config.data.module_type, "module");
        assert_eq!(
            config.serialized.exports.as_deref(),
            Some(r#"{".":"./a.js"}"#)
        );
        assert_eq!(config.serialized.imports.as_deref(), Some("#x"));
        assert_eq!(config.serialized.path, path.to_string_lossy());
    }

    #[test]
    fn unknown_type_reads_as_none() {
        let directory = tempfile::tempdir().unwrap();
        let path = write(directory.path(), r#"{"type":"unregistered"}"#);
        let config = read_package_config(&path, None).unwrap().unwrap();
        assert_eq!(config.data.module_type, "none");
    }

    #[test]
    fn invalid_documents_are_invalid_package_config() {
        let directory = tempfile::tempdir().unwrap();
        for contents in [
            "not json",
            "[]",
            "null",
            "\"text\"",
            r#"{"name":7}"#,
            r#"{"type":7}"#,
        ] {
            let path = write(directory.path(), contents);
            let error = read_package_config(&path, None).unwrap_err();
            assert_eq!(error.code(), "ERR_INVALID_PACKAGE_CONFIG", "{contents}");
            assert!(
                error.to_string().starts_with("Invalid package config "),
                "{error}"
            );
        }
        let path = directory.path().join("binary.json");
        fs::write(&path, [0xff, 0xfe, 0x00]).unwrap();
        assert!(
            read_package_config(&path, None).is_err(),
            "invalid UTF-8 is rejected"
        );
    }

    #[test]
    fn byte_order_mark_is_stripped() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("package.json");
        fs::write(&path, "\u{feff}{\"type\":\"commonjs\"}").unwrap();
        let config = read_package_config(&path, None).unwrap().unwrap();
        assert_eq!(config.data.module_type, "commonjs");
    }

    #[test]
    fn normalized_fields_drop_non_objects() {
        let directory = tempfile::tempdir().unwrap();
        let path = write(
            directory.path(),
            r#"{"exports":null,"imports":7,"name":"pkg"}"#,
        );
        let config = read_package_config(&path, None).unwrap().unwrap();
        assert_eq!(config.data.exports, None);
        assert_eq!(config.data.imports, None);
        let path = write(directory.path(), r#"{"exports":["./a.js"]}"#);
        let config = read_package_config(&path, None).unwrap().unwrap();
        assert_eq!(
            config.serialized.exports.as_deref(),
            Some(r#"["./a.js"]"#),
            "arrays are objects in the source semantics"
        );
    }

    #[test]
    fn import_context_extends_the_error_message() {
        let directory = tempfile::tempdir().unwrap();
        let path = write(directory.path(), "not json");
        let error = read_package_config(
            &path,
            Some(&ImportContext {
                base: "file:///importer/entry.mjs",
                specifier: Some("pkg"),
            }),
        )
        .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("while importing \"pkg\" from /importer/entry.mjs"),
            "{error}"
        );
    }
}
