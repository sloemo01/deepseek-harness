use dsh_lsp_lsp::units::u111a::{Location, QueryResult};
use percent_encoding::percent_decode_str;
use std::collections::HashMap;
use url::Url;

pub fn format_result(result: &QueryResult, max_locations: usize, cap: usize) -> String {
    match result {
        QueryResult::Locations {
            locations,
            resolved_workspace_uri,
        } => {
            let text = format_locations(locations, resolved_workspace_uri, max_locations);
            bound(&text, cap, "locations")
        }
        QueryResult::Hover { hover } => bound(
            hover
                .as_ref()
                .map_or("No hover information.", |hover| &hover.contents),
            cap,
            "hover",
        ),
    }
}

fn format_locations(locations: &[Location], workspace: &str, max_locations: usize) -> String {
    if locations.is_empty() {
        return "No results.".into();
    }
    let mut groups: Vec<Vec<String>> = Vec::new();
    let mut positions = HashMap::new();
    for location in locations.iter().take(max_locations) {
        let path = render_uri(&location.uri, workspace);
        let start = location.range.start;
        let entry = format!(
            "{path}:{}:{}",
            u128::from(start.line) + 1,
            u128::from(start.character) + 1
        );
        let group = positions.entry(path).or_insert_with(|| {
            groups.push(Vec::new());
            groups.len() - 1
        });
        groups[*group].push(entry);
    }
    let mut lines: Vec<_> = groups.into_iter().flatten().collect();
    let omitted = locations.len().saturating_sub(max_locations);
    if omitted > 0 {
        let plural = if omitted == 1 { "" } else { "s" };
        lines.push(format!(
            "… {omitted} more location{plural} omitted (limit {max_locations})."
        ));
    }
    lines.join("\n")
}

fn bound(text: &str, cap: usize, label: &str) -> String {
    if text.encode_utf16().take(cap.saturating_add(1)).count() <= cap {
        return text.into();
    }
    let notice = format!("\n… {label} truncated (limit {cap} characters).");
    let notice_len = notice.encode_utf16().count();
    if notice_len >= cap {
        return utf16_prefix(&notice, cap);
    }
    let mut prefix = utf16_prefix(text, cap - notice_len);
    prefix.push_str(&notice);
    prefix
}

fn utf16_prefix(text: &str, cap: usize) -> String {
    String::from_utf16_lossy(&text.encode_utf16().take(cap).collect::<Vec<_>>())
}

fn render_uri(uri: &str, workspace: &str) -> String {
    try_render_uri(uri, workspace).unwrap_or_else(|| uri.into())
}

fn try_render_uri(uri: &str, workspace: &str) -> Option<String> {
    if !uri.starts_with("file:") {
        return None;
    }
    let workspace = Url::parse(workspace).ok()?;
    let target = Url::parse(uri).ok()?;
    let windows = workspace.has_host() || has_windows_drive(workspace.path());
    let target_windows = windows && (target.has_host() || has_windows_drive(target.path()));
    let workspace = file_path(&workspace, windows)?;
    let target = file_path(&target, target_windows)?;
    if windows != target_windows {
        return Some(target);
    }
    let workspace_segments = path_segments(&workspace);
    let target_segments = path_segments(&target);
    let same = |a: &str, b: &str| {
        if windows {
            a.to_lowercase() == b.to_lowercase()
        } else {
            a == b
        }
    };
    if workspace_segments.len() > target_segments.len()
        || !workspace_segments
            .iter()
            .zip(&target_segments)
            .all(|(a, b)| same(a, b))
    {
        return Some(target);
    }
    let rest = &target_segments[workspace_segments.len()..];
    Some(if rest.is_empty() {
        ".".into()
    } else {
        rest.join("/")
    })
}

fn path_segments(path: &str) -> Vec<&str> {
    path.split('/')
        .filter(|segment| !segment.is_empty())
        .collect()
}

fn has_windows_drive(path: &str) -> bool {
    let Some(path) = path.strip_prefix('/') else {
        return false;
    };
    path.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && (path.get(1..2) == Some(":")
            || path
                .get(1..4)
                .is_some_and(|value| value.eq_ignore_ascii_case("%3A")))
}

fn file_path(url: &Url, windows: bool) -> Option<String> {
    if url.scheme() != "file" || (!windows && url.has_host()) {
        return None;
    }
    let path = url.path();
    for (index, _) in path.match_indices('%') {
        let encoded = path.get(index + 1..index + 3)?;
        if !encoded.bytes().all(|byte| byte.is_ascii_hexdigit())
            || encoded.eq_ignore_ascii_case("2f")
            || (windows && encoded.eq_ignore_ascii_case("5c"))
        {
            return None;
        }
    }
    let path = percent_decode_str(path).decode_utf8().ok()?;
    if path.contains('\0') {
        return None;
    }
    if !windows {
        return Some(path.into_owned());
    }
    let path = path.replace('\\', "/");
    if let Some(host) = url.host_str() {
        Some(format!("//{host}{path}"))
    } else {
        let drive = path.strip_prefix('/')?;
        (drive.as_bytes().get(1) == Some(&b':')).then(|| drive.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_lsp_lsp::units::u111a::{Position, Range};

    #[test]
    fn paths_follow_the_provider_platform_and_locations_keep_first_file_order() {
        assert_eq!(
            render_uri("file:///C:/Workspace/sub/a%20b.rs", "file:///c:/workspace"),
            "sub/a b.rs"
        );
        assert_eq!(
            render_uri("file://box/share/a.rs", "file://box/share"),
            "a.rs"
        );
        assert_eq!(
            render_uri("file:///root/repo2/b.rs", "file:///root/repo"),
            "/root/repo2/b.rs"
        );
        assert_eq!(
            render_uri("file:///root/repo/a%2Fb", "file:///root/repo"),
            "file:///root/repo/a%2Fb"
        );
        assert_eq!(render_uri("file:///a.rs", "file:///"), "a.rs");
        let position = Position {
            line: 1,
            character: 2,
        };
        let locations = [
            "file:///repo/a.rs",
            "other:x",
            "file:///repo/a.rs",
            "file:///repo/b.rs",
        ]
        .map(|uri| Location {
            uri: uri.into(),
            range: Range {
                start: position,
                end: position,
            },
        });
        assert_eq!(
            format_locations(&locations, "file:///repo", 3),
            "a.rs:2:3\na.rs:2:3\nother:x:2:3\n… 1 more location omitted (limit 3)."
        );
        assert_eq!(format_locations(&[], "file:///repo", 3), "No results.");
        assert_eq!(bound("😀text", 2, "hover"), "\n…");
    }
}
