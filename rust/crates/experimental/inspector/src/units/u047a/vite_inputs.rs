//! Immutable npm source discovery and generated frontend build inputs.
//!
//! Port of the deterministic fragments of `scripts/devtools/inputs.ts` (owned
//! cross-lane by u066a; replicated here because the vite pipeline owned by this
//! unit generates its virtual modules from them). npm package resolution itself
//! remains a JavaScript toolchain step.

use std::path::Path;

/// One flattened DevTools icon and its source location.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DevtoolsImage {
    pub source: String,
    pub name: String,
}

fn is_image_file(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".svg")
        || lower.ends_with(".png")
        || lower.ends_with(".avif")
        || lower.ends_with(".gif")
        || lower.ends_with(".webp")
        || lower.ends_with(".jpg")
        || lower.ends_with(".jpeg")
}

/// Enumerate icons in the flattened layout used by DevTools.
pub fn frontend_images(front_end: &Path) -> Result<Vec<DevtoolsImage>, String> {
    let mut files = Vec::new();
    for dir in [front_end.join("Images"), front_end.join("Images/src")] {
        let entries = std::fs::read_dir(&dir)
            .map_err(|error| format!("cannot read {}: {error}", dir.display()))?;
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if entry.path().is_file() && is_image_file(&name) {
                files.push(DevtoolsImage {
                    source: entry.path().to_string_lossy().into_owned(),
                    name,
                });
            }
        }
    }
    let mut names: Vec<&str> = files.iter().map(|file| file.name.as_str()).collect();
    names.sort();
    names.dedup();
    if names.len() != files.len() {
        return Err("DevTools flattened image filenames collide".to_owned());
    }
    files.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(files)
}

fn json_string(value: &str) -> String {
    dsh_prelude::serde_json::to_string(value).expect("strings always serialize")
}

/// Generate the stylesheet-backed icon module from the npm package's image files.
pub fn frontend_images_module(images: &[DevtoolsImage]) -> String {
    let mut module = String::from(
        "const sheet = new CSSStyleSheet(); sheet.replaceSync(\":root {}\");\nconst style = sheet.cssRules[0].style;\n",
    );
    let lines: Vec<String> = images
        .iter()
        .map(|image| {
            let stem = image
                .name
                .rsplit_once('.')
                .map(|(stem, _)| stem)
                .unwrap_or(&image.name);
            let property = format!("--image-file-{stem}");
            let url = format!("Images/{}", image.name);
            format!(
                "style.setProperty({}, 'url(\"' + new URL({}, document.baseURI).href + '\")');",
                json_string(&property),
                json_string(&url)
            )
        })
        .collect();
    module.push_str(&lines.join("\n"));
    module.push_str("\ndocument.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];");
    module
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn images_module_matches_upstream_template() {
        let images = vec![DevtoolsImage {
            source: "Images/src/checker.png".to_owned(),
            name: "checker.png".to_owned(),
        }];
        let module = frontend_images_module(&images);
        assert!(module.contains(
            "style.setProperty(\"--image-file-checker\", 'url(\"' + new URL(\"Images/checker.png\", document.baseURI).href + '\")');"
        ));
        assert!(module.starts_with("const sheet = new CSSStyleSheet();"));
        assert!(
            module.ends_with(
                "document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];"
            )
        );
    }

    #[test]
    fn image_extension_filter_matches_upstream() {
        assert!(is_image_file("a.svg"));
        assert!(is_image_file("b.png"));
        assert!(is_image_file("c.jpeg"));
        assert!(is_image_file("d.jpg"));
        assert!(is_image_file("e.webp"));
        assert!(is_image_file("f.avif"));
        assert!(is_image_file("g.gif"));
        assert!(!is_image_file("h.css"));
    }
}
