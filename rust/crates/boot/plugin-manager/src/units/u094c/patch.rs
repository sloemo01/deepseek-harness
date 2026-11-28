//! Pure enablement-patch decisions used by the comment-preserving file editor.

use serde_json::Value;

/// Flatten entries depth-first, following only groups addressable by patch composition.
pub fn flatten_entries(rows: &[Value]) -> Vec<Value> {
    let mut out = Vec::new();
    fn visit(row: &Value, out: &mut Vec<Value>) {
        out.push(row.clone());
        if row.get("group").and_then(Value::as_bool).unwrap_or(false) {
            if let Some(children) = row.get("config").and_then(Value::as_array) {
                for child in children {
                    visit(child, out);
                }
            }
        }
    }
    for row in rows {
        visit(row, &mut out);
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnabledPatchEdit {
    /// Existing matching override already carries the desired value.
    Unchanged,
    /// Replace the last matching override's `disabled` value.
    Update { index: usize, disabled: bool },
    /// Remove a switch-only override because remaining layers already imply the desired state.
    Remove { index: usize },
    /// Append `{id, disabled}` after existing insertions.
    Append { id: String, disabled: bool },
}

fn literal_disabled(row: &Value) -> Option<bool> {
    row.get("disabled").and_then(Value::as_bool)
}

fn implied_disabled(composed_without_patch: &[Value], id: &str) -> Option<bool> {
    flatten_entries(composed_without_patch)
        .iter()
        .rev()
        .find(|entry| entry.get("id").and_then(Value::as_str) == Some(id))
        .map(|entry| literal_disabled(entry).unwrap_or(false))
}

fn only_switch(patch: &Value) -> bool {
    patch.as_object().is_some_and(|object| {
        object.contains_key("id")
            && object.contains_key("disabled")
            && object.keys().all(|key| key == "id" || key == "disabled")
            && object["disabled"].is_boolean()
    })
}

/// Decide the semantic edit for one enablement request. The caller's YAML editor
/// applies this decision while preserving comments and anchors.
pub fn plugin_enabled_patch(
    patches: &[Value],
    composed_without_each: impl Fn(usize) -> Vec<Value>,
    composed_with_append: &[Value],
    id: &str,
    name: &str,
    enabled: bool,
) -> EnabledPatchEdit {
    let desired_disabled = !enabled;
    let mut target: Option<usize> = None;
    for (index, patch) in patches.iter().enumerate().rev() {
        let Some(object) = patch.as_object() else {
            continue;
        };
        if object.get("id").and_then(Value::as_str) != Some(id) || object.contains_key("insert") {
            continue;
        }
        if object
            .get("name")
            .and_then(Value::as_str)
            .is_none_or(|expected| expected == name)
        {
            target = Some(index);
            break;
        }
    }
    if let Some(index) = target {
        let patch = &patches[index];
        let implied = implied_disabled(&composed_without_each(index), id) == Some(desired_disabled);
        if only_switch(patch) && implied {
            return EnabledPatchEdit::Remove { index };
        }
        if literal_disabled(patch) == Some(desired_disabled) {
            return EnabledPatchEdit::Unchanged;
        }
        return EnabledPatchEdit::Update {
            index,
            disabled: desired_disabled,
        };
    }
    if implied_disabled(composed_with_append, id) == Some(desired_disabled) {
        EnabledPatchEdit::Unchanged
    } else {
        EnabledPatchEdit::Append {
            id: id.into(),
            disabled: desired_disabled,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn flattens_group_children_depth_first() {
        let rows = vec![
            json!({"id":"a","group":true,"config":[{"id":"b","group":true,"config":[{"id":"c"}]}]}),
        ];
        let ids: Vec<_> = flatten_entries(&rows)
            .iter()
            .map(|v| v["id"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(ids, ["a", "b", "c"]);
    }

    #[test]
    fn chooses_update_remove_append_or_unchanged() {
        let patches = vec![json!({"id":"x","name":"pkg","disabled":true})];
        assert_eq!(
            plugin_enabled_patch(&patches, |_| vec![], &[], "x", "pkg", true),
            EnabledPatchEdit::Update {
                index: 0,
                disabled: false
            }
        );
        assert_eq!(
            plugin_enabled_patch(
                &[json!({"id":"x","disabled":true})],
                |_| vec![json!({"id":"x","disabled":true})],
                &[],
                "x",
                "pkg",
                false
            ),
            EnabledPatchEdit::Remove { index: 0 }
        );
        assert_eq!(
            plugin_enabled_patch(&[], |_| vec![], &[json!({"id":"x"})], "x", "pkg", false),
            EnabledPatchEdit::Append {
                id: "x".into(),
                disabled: true
            }
        );
    }
}

use dsh_boot_app_boot::units::u093a::{
    bundle_patch_paths, compose_entries, load_optional_patches, read_profile_manifest,
    resolve_bundle_dir,
};
use dsh_util_atomic_write::{WriteFileAtomicOptions, write_file_atomic};
use std::fs;
use std::path::{Path, PathBuf};

/// Runtime locations needed to edit one profile patch file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginPatchContext {
    pub install_anchor: PathBuf,
    pub dir: PathBuf,
    pub patch_path: PathBuf,
}

#[derive(Debug, Clone)]
struct ItemSpan {
    start: usize,
    end: usize,
}

fn is_item_start(line: &str) -> bool {
    line.starts_with("- ") || line == "-" || line.starts_with("-\t")
}

fn item_spans(lines: &[&str]) -> Vec<ItemSpan> {
    let starts: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter_map(|(index, line)| is_item_start(line).then_some(index))
        .collect();
    starts
        .iter()
        .enumerate()
        .map(|(position, start)| {
            let end = starts.get(position + 1).copied().unwrap_or(lines.len());
            ItemSpan { start: *start, end }
        })
        .collect()
}

fn yaml_string(value: &str) -> String {
    if value
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | '@'))
        && !value.is_empty()
    {
        value.to_owned()
    } else {
        serde_json::to_string(value).unwrap_or_else(|_| "\"\"".into())
    }
}

fn scalar_line(disabled: bool) -> String {
    format!("  disabled: {}", if disabled { "true" } else { "false" })
}

fn replace_inline_disabled(line: &str, disabled: bool) -> Option<String> {
    let key = "disabled:";
    let start = line.find(key)? + key.len();
    let bytes = line.as_bytes();
    let mut end = start;
    while end < bytes.len() && !matches!(bytes[end], b',' | b'}') {
        end += 1;
    }
    Some(format!("{} {}{}", &line[..start], disabled, &line[end..]))
}

fn update_item(lines: &mut Vec<String>, span: &ItemSpan, disabled: bool) {
    if let Some(replaced) = replace_inline_disabled(&lines[span.start], disabled) {
        lines[span.start] = replaced;
        return;
    }
    if lines[span.start].contains('{') && lines[span.start].contains('}') {
        if let Some(close) = lines[span.start].rfind('}') {
            let mut line = lines[span.start].clone();
            line.insert_str(close, &format!(", disabled: {disabled}"));
            lines[span.start] = line;
            return;
        }
    }
    for index in span.start + 1..span.end {
        let line = &lines[index];
        let indent = line.len() - line.trim_start().len();
        if indent == 0 || !line.trim_start().starts_with("disabled:") {
            continue;
        }
        let comment = line.find('#').map(|position| line[position..].to_owned());
        let prefix = &line[..indent];
        lines[index] = format!(
            "{prefix}disabled: {}{}",
            disabled,
            comment.map(|c| format!(" {c}")).unwrap_or_default()
        );
        return;
    }
    let mut insert_at = span.start + 1;
    while insert_at < span.end {
        let trimmed = lines[insert_at].trim();
        if trimmed.starts_with('#') || trimmed.is_empty() {
            break;
        }
        insert_at += 1;
    }
    lines.insert(insert_at, scalar_line(disabled));
    if insert_at < span.end {
        for index in insert_at + 1..lines.len() {
            if is_item_start(&lines[index]) {
                break;
            }
        }
    }
}

fn structural_line(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return false;
    }
    line.starts_with('-') || line.starts_with(' ') || line.starts_with('\t')
}

fn remove_item(lines: &mut Vec<String>, span: &ItemSpan) {
    let mut kept: Vec<String> = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if index >= span.start && index < span.end && structural_line(line) {
            continue;
        }
        kept.push(line.clone());
    }
    // Removing a list item can leave only comments. YAML requires the document
    // itself to remain a sequence, so retain the explicit empty sequence.
    if !kept
        .iter()
        .any(|line| is_item_start(line) || line.trim() == "[]")
    {
        if let Some(position) = kept
            .iter()
            .position(|line| !line.trim().is_empty() && !line.trim_start().starts_with('#'))
        {
            kept.insert(position, "[]".into());
        } else {
            kept.push("[]".into());
        }
    }
    *lines = kept;
}

fn append_item(lines: &mut Vec<String>, id: &str, disabled: bool) {
    while lines.last().is_some_and(|line| line.trim().is_empty()) {
        lines.pop();
    }
    if lines.len() == 1 && lines[0].trim() == "[]" {
        lines.clear();
    } else if lines.iter().any(|line| line.trim() == "[]")
        && !lines.iter().any(|line| is_item_start(line))
    {
        lines.retain(|line| line.trim() != "[]");
    }
    if !lines.is_empty() {
        lines.push(String::new());
    }
    lines.push(format!("- id: {}", yaml_string(id)));
    lines.push(scalar_line(disabled));
}

pub fn bundle_patch_rows(context: &PluginPatchContext) -> Result<Vec<Vec<Value>>, String> {
    let manifest = read_profile_manifest("dsh", &context.dir)?;
    let mut overlays = Vec::new();
    for name in manifest.bundles() {
        let package_dir = resolve_bundle_dir("dsh", &name, &context.install_anchor, &context.dir)?;
        let package = read_profile_manifest("dsh", &package_dir)?;
        let Some(bundle) = package.bundle().cloned() else {
            continue;
        };
        for file in bundle_patch_paths(&package_dir, &bundle)? {
            if let Some(rows) = load_optional_patches("dsh", &file)? {
                overlays.push(rows);
            }
        }
    }
    Ok(overlays)
}

/// Update the last applicable enablement override in `cordis.yml` without
/// discarding comments, aliases, expressions, or unrelated entries.
///
/// Returns whether the file changed. Malformed/non-sequence YAML is rejected
/// before the atomic write, so the existing file is never partially replaced.
pub async fn write_plugin_enabled(
    context: &PluginPatchContext,
    id: &str,
    name: &str,
    enabled: bool,
) -> Result<bool, String> {
    let original = match fs::read_to_string(&context.patch_path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error.to_string()),
    };
    let patches = load_optional_patches("dsh", &context.patch_path)?.unwrap_or_default();
    let bundle_rows = bundle_patch_rows(context)?;
    let composition = |exclude: Option<usize>| {
        // `readBundlePatches` in the launcher supplies already-composed bundle
        // layer rows as one ordered patch stream before the profile patch. Raw
        // overlay rows are flattened here for the same comparison: later rows
        // override earlier rows in one composition input.
        let mut rows: Vec<Value> = bundle_rows.clone().into_iter().flatten().collect();
        rows.extend(
            patches
                .iter()
                .enumerate()
                .filter(|(index, _)| Some(*index) != exclude)
                .map(|(_, row)| row.clone()),
        );
        compose_entries(&[rows])
    };
    let decision = plugin_enabled_patch(
        &patches,
        |index| composition(Some(index)),
        &composition(None),
        id,
        name,
        enabled,
    );
    if decision == EnabledPatchEdit::Unchanged {
        return Ok(false);
    }
    let mut lines: Vec<String> = original.lines().map(str::to_owned).collect();
    if original.ends_with('\n') {
        // `lines()` drops the terminal empty logical line; output adds it back.
    }
    let spans = item_spans(&lines.iter().map(String::as_str).collect::<Vec<_>>());
    match decision {
        EnabledPatchEdit::Unchanged => return Ok(false),
        EnabledPatchEdit::Update { index, disabled } => {
            let Some(span) = spans.get(index) else {
                return Err(format!("dsh: patch entry {index} cannot be edited safely"));
            };
            update_item(&mut lines, span, disabled);
        }
        EnabledPatchEdit::Remove { index } => {
            let Some(span) = spans.get(index) else {
                return Err(format!("dsh: patch entry {index} cannot be edited safely"));
            };
            // Anchors and aliases are syntax the semantic JSON projection cannot
            // see. Removing one could orphan a later alias, so such a switch is
            // updated in place even when composition would make it redundant.
            let anchored = lines[span.start..span.end]
                .iter()
                .any(|line| line.contains('&') || line.contains('*'));
            if anchored {
                update_item(&mut lines, span, !enabled);
            } else {
                remove_item(&mut lines, span);
            }
        }
        EnabledPatchEdit::Append { id, disabled } => append_item(&mut lines, &id, disabled),
    }
    let mut output = lines.join("\n");
    output.push('\n');
    if output == original {
        return Ok(false);
    }
    // Validate before replacing the user's document. This catches scanner
    // mistakes as well as syntax generated for unusual identifiers.
    let temp = context.patch_path.with_extension("cordis.yml.validate");
    fs::write(&temp, &output).map_err(|e| e.to_string())?;
    let valid = load_optional_patches("dsh", &temp).map(|_| ());
    let _ = fs::remove_file(&temp);
    valid?;
    write_file_atomic(
        &context.patch_path,
        output,
        WriteFileAtomicOptions {
            mode: 0o600,
            dir_mode: None,
        },
    )
    .await
    .map_err(|e| e.to_string())?;
    Ok(true)
}
