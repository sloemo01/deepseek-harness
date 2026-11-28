//! Review-layer classification from `.gitattributes`, configured globs, and built-in rules for migration unit `u050a`.

use super::diff::ParsedDiffFile;
use crate::units::u044::types::{ForgeDiffFile, ForgeFileLayer};
use crate::units::u044::wildmatch::wildmatch_regex;

pub const ATTRIBUTES_PATH: &str = ".gitattributes";
pub const LAYER_ATTRIBUTE: &str = "dsh-review-layer";
const GENERATED: &str = "linguist-generated";

pub const BUILT_IN_TEST_PATHS: &[&str] = &[
    "**/test/**",
    "**/tests/**",
    "**/Tests/**",
    "**/__tests__/**",
    "**/spec/**",
    "**/e2e/**",
    "**/testdata/**",
    "**/__mocks__/**",
    "**/__fixtures__/**",
    "**/*.Tests/**",
    "**/*.spec.*",
    "**/*.test.*",
    "**/*.e2e.*",
    "**/*_test.go",
    "**/test_*.py",
    "**/*_test.py",
    "**/conftest.py",
    "**/*_spec.rb",
    "**/__snapshots__/**",
    "**/*.snap",
    "**/locales/**",
    "**/*.po",
    "**/*.pot",
    "**/*.lproj/*.strings",
    "**/res/values-*/strings.xml",
    "**/package-lock.json",
    "**/npm-shrinkwrap.json",
    "**/pnpm-lock.yaml",
    "**/yarn.lock",
    "**/bun.lock",
    "**/bun.lockb",
    "**/Cargo.lock",
    "**/go.sum",
    "**/poetry.lock",
    "**/uv.lock",
    "**/Pipfile.lock",
    "**/Gemfile.lock",
    "**/composer.lock",
    "**/Package.resolved",
    "**/packages.lock.json",
    "**/gradle.lockfile",
    "**/pubspec.lock",
    "**/mix.lock",
    "**/flake.lock",
];

pub const BUILT_IN_INTERFACE_PATHS: &[&str] = &[
    "**/package.json",
    "**/go.mod",
    "**/Cargo.toml",
    "**/pyproject.toml",
    "**/setup.py",
    "**/setup.cfg",
    "**/Gemfile",
    "**/*.gemspec",
    "**/pom.xml",
    "**/build.gradle",
    "**/build.gradle.kts",
    "**/*.csproj",
    "**/Package.swift",
    "**/composer.json",
    "**/pubspec.yaml",
    "**/mix.exs",
    "**/*.d.ts",
    "**/*.d.mts",
    "**/*.d.cts",
    "**/*.pyi",
    "**/*.h",
    "**/*.hpp",
    "**/*.proto",
    "**/*.graphql",
    "**/*.graphqls",
    "**/*.thrift",
    "**/openapi.{json,yaml,yml}",
    "**/swagger.{json,yaml,yml}",
];

fn expand_braces(pattern: &str) -> Vec<String> {
    let Some(start) = pattern.find('{') else {
        return vec![pattern.to_string()];
    };
    let mut depth = 0usize;
    let mut end = None;
    for (index, c) in pattern.char_indices().skip(start) {
        if c == '{' {
            depth += 1
        }
        if c == '}' {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                end = Some(index);
                break;
            }
        }
    }
    let Some(end) = end else {
        return vec![pattern.to_string()];
    };
    let mut out = Vec::new();
    for choice in pattern[start + 1..end].split(',') {
        for tail in expand_braces(&pattern[end + 1..]) {
            out.push(format!("{}{}{}", &pattern[..start], choice, tail));
        }
    }
    out
}

fn pattern_matches(pattern: &str, path: &str) -> bool {
    expand_braces(pattern)
        .into_iter()
        .any(|expanded| wildmatch_regex(&expanded).is_some_and(|re| re.is_match(path)))
}

fn matcher(globs: &[String]) -> impl Fn(&str) -> bool + '_ {
    move |path| globs.iter().any(|glob| pattern_matches(glob, path))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PathAttributes {
    pub layer: Option<ForgeFileLayer>,
    pub generated: bool,
}

fn layer_of(value: &str) -> Option<ForgeFileLayer> {
    match value {
        "interface" => Some(ForgeFileLayer::Interface),
        "implementation" => Some(ForgeFileLayer::Implementation),
        "test" => Some(ForgeFileLayer::Test),
        _ => None,
    }
}

/// Read root `.gitattributes`; later lines override earlier lines, as Git attributes do.
pub fn attributes_of(attributes: &str) -> impl Fn(&str) -> PathAttributes + '_ {
    #[derive(Clone, Copy)]
    struct Rule {
        layer: Option<Option<ForgeFileLayer>>,
        generated: Option<Option<bool>>,
        pattern_start: usize,
        pattern_end: usize,
        basename: bool,
    }
    let mut rules = Vec::new();
    for raw in attributes.lines() {
        let fields: Vec<&str> = raw.trim().split_whitespace().collect();
        let Some(pattern) = fields.first().copied() else {
            continue;
        };
        if pattern.is_empty()
            || pattern.starts_with('#')
            || pattern.starts_with("[attr]")
            || pattern.starts_with('"')
            || pattern.starts_with('!')
            || pattern.ends_with('/')
        {
            continue;
        }
        let mut layer = None;
        let mut generated = None;
        for field in &fields[1..] {
            if *field == GENERATED || *field == concat!("linguist-generated", "=true") {
                generated = Some(Some(true))
            } else if *field == concat!("-", "linguist-generated")
                || *field == concat!("linguist-generated", "=false")
            {
                generated = Some(Some(false))
            } else if *field == concat!("!", "linguist-generated") {
                generated = Some(None)
            } else if let Some(value) = field.strip_prefix(concat!("dsh-review-layer", "=")) {
                layer = Some(layer_of(value))
            } else if *field == concat!("-", "dsh-review-layer")
                || *field == concat!("!", "dsh-review-layer")
            {
                layer = Some(None)
            }
        }
        if layer.is_none() && generated.is_none() {
            continue;
        }
        let unanchored = pattern.strip_prefix('/').unwrap_or(pattern);
        if wildmatch_regex(unanchored).is_none() {
            continue;
        }
        // Store offsets instead of compiling here; the closure owns no per-rule regex and can compile repeatedly.
        let start = unanchored.as_ptr() as usize - attributes.as_ptr() as usize;
        rules.push(Rule {
            layer,
            generated,
            pattern_start: start,
            pattern_end: start + unanchored.len(),
            basename: !pattern.contains('/'),
        });
    }
    move |path| {
        let mut layer: Option<Option<ForgeFileLayer>> = None;
        let mut generated: Option<Option<bool>> = None;
        for rule in &rules {
            let pattern = &attributes[rule.pattern_start..rule.pattern_end];
            let Some(re) = wildmatch_regex(pattern) else {
                continue;
            };
            let matched = if rule.basename {
                path.rsplit('/')
                    .next()
                    .is_some_and(|base| re.is_match(base))
            } else {
                re.is_match(path)
            };
            if !matched {
                continue;
            }
            if let Some(value) = rule.layer {
                layer = Some(value)
            }
            if let Some(value) = rule.generated {
                generated = Some(value)
            }
        }
        PathAttributes {
            layer: layer.flatten(),
            generated: generated.flatten().unwrap_or(false),
        }
    }
}

/// Configured and built-in file-layer classifier.
pub struct FileLayers {
    test_paths: Vec<String>,
    interface_paths: Vec<String>,
    built_in_tests: Vec<String>,
    built_in_interfaces: Vec<String>,
}

impl FileLayers {
    pub fn new(test_paths: Vec<String>, interface_paths: Vec<String>) -> Self {
        Self {
            test_paths,
            interface_paths,
            built_in_tests: BUILT_IN_TEST_PATHS
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            built_in_interfaces: BUILT_IN_INTERFACE_PATHS
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
        }
    }

    pub fn classify(&self, files: &[ParsedDiffFile], attributes: &str) -> Vec<ForgeDiffFile> {
        let attributes_at = attributes_of(attributes);
        files
            .iter()
            .map(|file| {
                let attrs = attributes_at(&file.path);
                let layer = attrs
                    .layer
                    .or(if attrs.generated {
                        Some(ForgeFileLayer::Test)
                    } else {
                        None
                    })
                    .or(if matcher(&self.test_paths)(&file.path) {
                        Some(ForgeFileLayer::Test)
                    } else {
                        None
                    })
                    .or(if matcher(&self.interface_paths)(&file.path) {
                        Some(ForgeFileLayer::Interface)
                    } else {
                        None
                    })
                    .or(if matcher(&self.built_in_tests)(&file.path) {
                        Some(ForgeFileLayer::Test)
                    } else {
                        None
                    })
                    .or(if matcher(&self.built_in_interfaces)(&file.path) {
                        Some(ForgeFileLayer::Interface)
                    } else {
                        None
                    })
                    .unwrap_or(ForgeFileLayer::Implementation);
                ForgeDiffFile {
                    layer,
                    ..file.clone()
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u050a::diff::untracked_file;

    #[test]
    fn classifies_attributes_and_built_ins() {
        let layers = FileLayers::new(vec![], vec![]);
        let files = vec![
            untracked_file("src/lib.rs", b"x"),
            untracked_file("tests/x.rs", b"x"),
            untracked_file("openapi.yaml", b"x"),
        ];
        let out = layers.classify(&files, "src/lib.rs dsh-review-layer=interface\n");
        assert_eq!(out[0].layer, ForgeFileLayer::Interface);
        assert_eq!(out[1].layer, ForgeFileLayer::Test);
        assert_eq!(out[2].layer, ForgeFileLayer::Interface);
    }
}
