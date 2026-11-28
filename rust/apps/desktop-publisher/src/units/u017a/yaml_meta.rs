use dsh_prelude::anyhow::{Result, anyhow};
use dsh_prelude::yaml_rust2::YamlLoader;
use dsh_prelude::yaml_rust2::yaml::{Hash, Yaml};

/// Parse one YAML document and validate the electron-builder metadata shape while preserving
/// unknown fields exactly as update metadata does.
pub fn parse_update_metadata(contents: &str) -> Result<Yaml> {
    if contents.len() > 1024 * 1024 {
        return Err(anyhow!("desktop rollout: metadata exceeds 1 MiB"));
    }
    let parsed = YamlLoader::load_from_str(contents)
        .map_err(|_| anyhow!("desktop rollout: invalid update metadata"))?;
    let Some(document) = parsed.first() else {
        return Err(anyhow!("desktop rollout: invalid update metadata"));
    };
    validate_update_metadata(document)?;
    Ok(document.clone())
}

fn key(name: &str) -> Yaml {
    Yaml::String(name.to_string())
}

fn string_field<'a>(hash: &'a Hash, name: &str) -> Option<&'a str> {
    hash.get(&key(name)).and_then(Yaml::as_str)
}

fn validate_update_metadata(value: &Yaml) -> Result<()> {
    let Some(hash) = value.as_hash() else {
        return Err(anyhow!("desktop rollout: invalid update metadata"));
    };
    if string_field(hash, "version").is_none() {
        return Err(anyhow!("desktop rollout: invalid update metadata"));
    }
    let Some(files) = hash.get(&key("files")).and_then(Yaml::as_vec) else {
        return Err(anyhow!("desktop rollout: invalid update metadata"));
    };
    if files.len() != 1 {
        return Err(anyhow!("desktop rollout: invalid update metadata"));
    }
    let Some(file) = files[0].as_hash() else {
        return Err(anyhow!("desktop rollout: invalid update metadata"));
    };
    let valid_file = string_field(file, "url").is_some()
        && file
            .get(&key("size"))
            .and_then(Yaml::as_i64)
            .is_some_and(|size| size > 0)
        && string_field(file, "sha512").is_some();
    if !valid_file {
        return Err(anyhow!("desktop rollout: invalid update metadata"));
    }
    if hash.get(&key("path")).is_some_and(|v| v.as_str().is_none())
        || hash
            .get(&key("sha512"))
            .is_some_and(|v| v.as_str().is_none())
    {
        return Err(anyhow!("desktop rollout: invalid update metadata"));
    }
    if let Some(percentage) = hash.get(&key("stagingPercentage")) {
        if percentage.as_i64().is_none_or(|v| !(0..=100).contains(&v)) {
            return Err(anyhow!("desktop rollout: invalid update metadata"));
        }
    }
    Ok(())
}

pub fn metadata_version(metadata: &Yaml) -> Option<&str> {
    metadata.as_hash().and_then(|h| string_field(h, "version"))
}

pub fn metadata_file(metadata: &Yaml) -> Option<&Hash> {
    metadata
        .as_hash()?
        .get(&key("files"))?
        .as_vec()?
        .first()?
        .as_hash()
}

pub fn metadata_file_string<'a>(metadata: &'a Yaml, name: &str) -> Option<&'a str> {
    metadata_file(metadata).and_then(|file| string_field(file, name))
}

pub fn metadata_file_size(metadata: &Yaml) -> Option<i64> {
    metadata_file(metadata).and_then(|file| file.get(&key(name_for_size())).and_then(Yaml::as_i64))
}

fn name_for_size() -> &'static str {
    "size"
}

pub fn metadata_optional_string<'a>(metadata: &'a Yaml, name: &str) -> Option<&'a str> {
    metadata.as_hash().and_then(|hash| string_field(hash, name))
}

pub fn metadata_percentage(metadata: &Yaml) -> i64 {
    metadata
        .as_hash()
        .and_then(|hash| hash.get(&key("stagingPercentage")))
        .and_then(Yaml::as_i64)
        .unwrap_or(100)
}

/// Return a copy of the metadata without `stagingPercentage`, for deep feed identity comparison.
fn yaml_hash_mut(value: &mut Yaml) -> Option<&mut Hash> {
    match value {
        Yaml::Hash(hash) => Some(hash),
        _ => None,
    }
}

fn yaml_vec_mut(value: &mut Yaml) -> Option<&mut Vec<Yaml>> {
    match value {
        Yaml::Array(array) => Some(array),
        _ => None,
    }
}

pub fn without_staging_percentage(metadata: &Yaml) -> Yaml {
    let mut copy = metadata.clone();
    if let Some(hash) = yaml_hash_mut(&mut copy) {
        hash.remove(&key("stagingPercentage"));
    }
    copy
}

pub fn set_staging_percentage(metadata: &Yaml, percentage: i64) -> Yaml {
    let mut copy = metadata.clone();
    if let Some(hash) = yaml_hash_mut(&mut copy) {
        hash.insert(key("stagingPercentage"), Yaml::Integer(percentage));
    }
    copy
}

pub fn replace_file_url(metadata: &Yaml, url: &str, replace_path: bool) -> Yaml {
    let mut copy = metadata.clone();
    if let Some(files) = yaml_hash_mut(&mut copy)
        .and_then(|hash| hash.get_mut(&key("files")))
        .and_then(yaml_vec_mut)
        .and_then(|files| files.first_mut())
        .and_then(yaml_hash_mut)
    {
        files.insert(key("url"), Yaml::String(url.to_string()));
    }
    if replace_path {
        if let Some(hash) = yaml_hash_mut(&mut copy) {
            hash.insert(key("path"), Yaml::String(url.to_string()));
        }
    }
    copy
}

fn plain_string_safe(value: &str) -> bool {
    if value.is_empty()
        || value.starts_with(|c: char| c.is_whitespace())
        || value.ends_with(|c: char| c.is_whitespace())
        || value.contains('\n')
        || value.contains('\r')
        || value.contains('\t')
        || value.contains('\0')
        || value.contains(": ")
        || value.contains(" #")
        || value.starts_with([
            '-', '?', ':', ',', '[', ']', '{', '}', '#', '&', '*', '!', '|', '>', '@', '`', '"',
            '\'', '%',
        ])
    {
        return false;
    }
    !matches!(
        value,
        "null" | "Null" | "NULL" | "~" | "true" | "True" | "TRUE" | "false" | "False" | "FALSE"
    ) && value.parse::<i64>().is_err()
        && value.parse::<f64>().is_err()
}

fn scalar(value: &Yaml) -> String {
    match value {
        Yaml::Real(v) => v.clone(),
        Yaml::Integer(v) => v.to_string(),
        Yaml::String(v) => {
            if plain_string_safe(v) {
                v.clone()
            } else {
                dsh_prelude::serde_json::to_string(v).unwrap_or_else(|_| "\"\"".to_string())
            }
        }
        Yaml::Boolean(v) => v.to_string(),
        Yaml::Null | Yaml::BadValue | Yaml::Alias(_) => "null".to_string(),
        Yaml::Array(_) | Yaml::Hash(_) => unreachable!(),
    }
}

fn write_yaml_value(value: &Yaml, indent: usize, output: &mut String) {
    match value {
        Yaml::Hash(hash) => {
            if hash.is_empty() {
                output.push_str("{}");
                return;
            }
            let mut first = true;
            for (name, child) in hash {
                if !first {
                    output.push('\n');
                }
                first = false;
                output.push_str(&" ".repeat(indent));
                output.push_str(&scalar(name));
                match child {
                    Yaml::Hash(child_hash) if !child_hash.is_empty() => {
                        output.push(':');
                        output.push('\n');
                        write_yaml_value(child, indent + 2, output);
                    }
                    Yaml::Array(children) if !children.is_empty() => {
                        output.push(':');
                        output.push('\n');
                        write_yaml_value(child, indent, output);
                    }
                    _ => {
                        output.push_str(": ");
                        write_yaml_value(child, indent + 2, output);
                    }
                }
            }
        }
        Yaml::Array(children) => {
            if children.is_empty() {
                output.push_str("[]");
                return;
            }
            let mut first = true;
            for child in children {
                if !first {
                    output.push('\n');
                }
                first = false;
                output.push_str(&" ".repeat(indent));
                output.push_str("- ");
                match child {
                    Yaml::Hash(hash) if !hash.is_empty() => {
                        let mut nested = String::new();
                        write_yaml_value(child, indent + 2, &mut nested);
                        let mut lines = nested.lines();
                        if let Some(first_line) = lines.next() {
                            output.push_str(first_line.trim_start());
                            for line in lines {
                                output.push('\n');
                                output.push_str(line);
                            }
                        }
                    }
                    Yaml::Array(_) => write_yaml_value(child, indent + 2, output),
                    _ => output.push_str(&scalar(child)),
                }
            }
        }
        _ => output.push_str(&scalar(value)),
    }
}

/// Dump a YAML value in the block style produced by `js-yaml` for electron-builder metadata.
pub fn dump_yaml(value: &Yaml) -> String {
    let mut output = String::new();
    write_yaml_value(value, 0, &mut output);
    output.push('\n');
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_round_trips_core_shape() {
        let parsed = parse_update_metadata(
            "version: 1.0.0\nfiles:\n  - url: payload.zip\n    sha512: abc\n    size: 12\n",
        )
        .unwrap();
        assert_eq!(metadata_version(&parsed), Some("1.0.0"));
        assert_eq!(metadata_file_string(&parsed, "url"), Some("payload.zip"));
        assert_eq!(metadata_file_size(&parsed), Some(12));
        assert_eq!(metadata_percentage(&parsed), 100);
        let changed = set_staging_percentage(&parsed, 25);
        assert_eq!(metadata_percentage(&changed), 25);
        assert_eq!(
            without_staging_percentage(&changed),
            without_staging_percentage(&parsed)
        );
    }
}
