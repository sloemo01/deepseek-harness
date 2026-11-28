//! Human-readable pack reporting.

use super::pack::PackResult;

pub fn format_pack_report(result: &PackResult) -> String {
    let mut lines = vec![
        format!(
            "Packed {} entries ({} JavaScript entries, {} rewritten)",
            result.files.len(),
            result.javascript_entries,
            result.rewritten_entries
        ),
        format!(
            "Packages: {} materialized, {} workspace",
            result.packages.len(),
            result.workspace_packages
        ),
    ];
    if result.dropped_javascript_entries > 0 {
        lines.push(format!(
            "Dropped unreachable JavaScript entries: {}",
            result.dropped_javascript_entries
        ));
    }
    if !result.lazy_archives.is_empty() {
        lines.push(format!("Lazy archives: {}", result.lazy_archives.len()));
    }
    for missing in &result.missing {
        lines.push(format!("Missing dependency: {missing}"));
    }
    for unsupported in &result.unsupported_entries {
        lines.push(format!("Unsupported module syntax retained: {unsupported}"));
    }
    for request in &result.unresolved_external_requests {
        lines.push(format!("Unresolved external request: {request}"));
    }
    lines.join("\n")
}
