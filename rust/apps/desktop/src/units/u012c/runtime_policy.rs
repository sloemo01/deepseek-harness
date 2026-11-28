//! Desktop-only omissions from installed production npm packages.

use crate::units::u012b::common::Target;

pub fn desktop_runtime_file_exclusion(
    path: &str,
    target: &Target,
    office_engine: &str,
) -> Option<&'static str> {
    let parts: Vec<&str> = path.split(['/', '\\']).collect();
    if parts.iter().any(|part| {
        matches!(
            *part,
            ".bin" | ".pnpm" | ".modules.yaml" | ".pnpm-workspace-state-v1.json"
        )
    }) {
        return Some("package-manager metadata");
    }
    let file = parts.last().copied().unwrap_or("");
    if file.ends_with(".js.map")
        || file.ends_with(".cjs.map")
        || file.ends_with(".mjs.map")
        || file.ends_with(".ts.map")
        || file.ends_with(".cts.map")
        || file.ends_with(".mts.map")
        || file.ends_with(".css.map")
    {
        return Some("source map");
    }
    if file.ends_with(".d.ts") || file.ends_with(".d.cts") || file.ends_with(".d.mts") {
        return Some("TypeScript declaration");
    }
    if file.ends_with(".tsbuildinfo") {
        return Some("TypeScript build cache");
    }
    let node_index = parts
        .iter()
        .rposition(|part| *part == "node_modules")
        .map(|index| index + 1)
        .unwrap_or(0);
    let package_parts = &parts[node_index.min(parts.len())..];
    let name_parts = if package_parts
        .first()
        .is_some_and(|part| part.starts_with('@'))
    {
        2
    } else {
        1
    };
    let name = package_parts
        .iter()
        .take(name_parts)
        .copied()
        .collect::<Vec<_>>()
        .join("/");
    let entry = package_parts
        .iter()
        .skip(name_parts)
        .copied()
        .collect::<Vec<_>>()
        .join("/");
    if name.starts_with("@deepseek-ai/libreoffice-kit-")
        && name != format!("@deepseek-ai/libreoffice-kit-{office_engine}")
    {
        return Some("LibreOffice other platform");
    }
    if name == "fs-ext" {
        if entry.starts_with("build/Release/obj")
            || entry.starts_with("build/Debug/obj")
            || matches!(
                entry.as_str(),
                "build/Release/fs_ext.exp"
                    | "build/Release/fs_ext.lib"
                    | "build/Release/fs_ext.pdb"
                    | "build/Release/fs_ext.iobj"
                    | "build/Release/fs_ext.ipdb"
                    | "build/Debug/fs_ext.exp"
                    | "build/Debug/fs_ext.lib"
                    | "build/Debug/fs_ext.pdb"
                    | "build/Debug/fs_ext.iobj"
                    | "build/Debug/fs_ext.ipdb"
            )
        {
            return Some("fs-ext compiler output");
        }
        if matches!(
            entry.as_str(),
            "build/binding.sln"
                | "build/config.gypi"
                | "build/fs_ext.vcxproj"
                | "build/fs_ext.vcxproj.filters"
        ) {
            return Some("fs-ext build configuration");
        }
    }
    if name == "@mixmark-io/domino" && (entry == "test" || entry.starts_with("test/")) {
        return Some("Domino test fixtures");
    }
    if name == "@mixmark-io/domino" && (entry == ".yarn" || entry.starts_with(".yarn/")) {
        return Some("Domino development tooling");
    }
    if name == "node-pty"
        && target.platform != "win32"
        && (entry == "third_party/conpty" || entry.starts_with("third_party/conpty/"))
    {
        return Some("node-pty Windows ConPTY sources");
    }
    if name == "node-pty" && entry.starts_with("prebuilds/") {
        let platform = package_parts.get(name_parts + 1).copied();
        if platform
            .is_some_and(|platform| platform != format!("{}-{}", target.platform, target.arch))
        {
            return Some("node-pty other platform");
        }
        if file.ends_with(".pdb") {
            return Some("node-pty debug symbols");
        }
    }
    if name == "@koromix/koffi-win32-x64" && entry == "win32_x64/koffi.lib" {
        return Some("Koffi import library");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exclusions() {
        let target = Target::new("win32", "x64");
        assert_eq!(
            desktop_runtime_file_exclusion("node_modules/x/lib/index.js.map", &target, "win-x64"),
            Some("source map")
        );
        assert_eq!(
            desktop_runtime_file_exclusion(
                "node_modules/node-pty/prebuilds/linux-x64/pty.node",
                &target,
                "win-x64"
            ),
            Some("node-pty other platform")
        );
        assert_eq!(
            desktop_runtime_file_exclusion(
                "node_modules/node-pty/prebuilds/win32-x64/pty.node",
                &target,
                "win-x64"
            ),
            None
        );
    }
}
