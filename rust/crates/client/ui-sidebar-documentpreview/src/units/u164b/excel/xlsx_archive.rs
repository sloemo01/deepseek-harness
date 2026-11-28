//! XLSX preview copies without DrawingML parts; worksheet XML and source bytes remain untouched.

use std::collections::{HashMap, HashSet};

use super::model::ExcelUnsupportedFeature;
use super::xml::{XmlEvent, decode_xml, parse_xml, resolve_part};
use super::zip::{ZipEntry, unzip, zip_store};

/// OPC compares part names using ASCII case equivalence, leaving ZIP names intact.
pub fn part_key(path: &str) -> String {
    path.chars()
        .map(|character| {
            if character.is_ascii_uppercase() {
                character.to_ascii_lowercase()
            } else {
                character
            }
        })
        .collect()
}

/// Owns the unpacked preview copy and its detected unsupported content.
pub struct XlsxPreviewArchive {
    /// Detected workbook content that the preview does not display, in first detection order.
    pub unsupported_features: Vec<ExcelUnsupportedFeature>,
    bytes: Vec<u8>,
    entries: Vec<ZipEntry>,
    parts: HashMap<String, usize>,
}

impl XlsxPreviewArchive {
    /// Read an archive without modifying the borrowed source buffer.
    pub fn new(bytes: &[u8]) -> Result<Self, String> {
        let entries = unzip(bytes).map_err(|error| error.to_string())?;
        let mut parts = HashMap::new();
        for (index, entry) in entries.iter().enumerate() {
            let key = part_key(&entry.path);
            if parts.contains_key(&key) {
                return Err(format!("Ambiguous XLSX part: {}", entry.path));
            }
            parts.insert(key, index);
        }
        Ok(Self {
            unsupported_features: Vec::new(),
            bytes: bytes.to_vec(),
            entries,
            parts,
        })
    }

    /// Omit DrawingML parts before the workbook parser reads them.
    /// Returns source bytes when no parts were omitted, otherwise an uncompressed temporary ZIP.
    pub fn without_drawings(&mut self) -> Result<Vec<u8>, String> {
        let mut omitted = HashSet::new();
        let entries_snapshot = self.entries.clone();
        for entry in &entries_snapshot {
            if is_conventional_drawing(&entry.path) {
                omitted.insert(part_key(&entry.path));
            }
            let Some((prefix, file)) = relationship_owner(&entry.path) else {
                continue;
            };
            let owner = format!("{prefix}{file}");
            let xml = decode_xml(&entry.data).map_err(|error| error.to_string())?;
            let events = parse_xml(&xml).map_err(|error| error.to_string())?;
            for event in events {
                let XmlEvent::Start {
                    name, attributes, ..
                } = event
                else {
                    continue;
                };
                if name != "Relationship"
                    || attributes
                        .get("TargetMode")
                        .is_some_and(|mode| mode == "External")
                {
                    continue;
                }
                let relationship_type = attributes
                    .get("Type")
                    .map(|value| {
                        value.replacen(
                            "http://purl.oclc.org/ooxml/officeDocument/relationships/",
                            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/",
                            1,
                        )
                    })
                    .unwrap_or_default();
                let drawing = relationship_type
                    == "http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing";
                if !drawing
                    && relationship_type
                        != "http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet"
                {
                    continue;
                }
                let target_attribute = attributes
                    .get("Target")
                    .ok_or_else(|| "Missing XLSX relationship target".to_owned())?;
                let target =
                    resolve_part(&owner, target_attribute).map_err(|error| error.to_string())?;
                let index = self
                    .parts
                    .get(&part_key(&target))
                    .copied()
                    .ok_or_else(|| format!("Missing XLSX part: {target}"))?;
                let content = self.entries[index].data.clone();
                self.inspect_content(&content)?;
                if drawing {
                    omitted.insert(part_key(&target));
                    let split = target.rfind('/');
                    let (directory, file) = split.map_or(("", target.as_str()), |index| {
                        (&target[..index + 1], &target[index + 1..])
                    });
                    omitted.insert(part_key(&format!("{directory}_rels/{file}.rels")));
                }
            }
        }
        let retained: Vec<ZipEntry> = entries_snapshot
            .into_iter()
            .filter(|entry| !omitted.contains(&part_key(&entry.path)))
            .collect();
        if retained.len() == self.entries.len() {
            Ok(self.bytes.clone())
        } else {
            zip_store(&retained).map_err(|error| error.to_string())
        }
    }

    fn inspect_content(&mut self, bytes: &[u8]) -> Result<(), String> {
        let xml = decode_xml(bytes).map_err(|error| error.to_string())?;
        let events = parse_xml(&xml).map_err(|error| error.to_string())?;
        for event in events {
            let XmlEvent::Start { name, .. } = event else {
                continue;
            };
            let feature = match name.as_str() {
                "chart" => Some(ExcelUnsupportedFeature::Charts),
                "pic" | "picture" => Some(ExcelUnsupportedFeature::Images),
                "sp" | "grpSp" | "cxnSp" => Some(ExcelUnsupportedFeature::Shapes),
                "conditionalFormatting" => Some(ExcelUnsupportedFeature::ConditionalFormatting),
                _ => None,
            };
            if let Some(feature) = feature {
                self.add_feature(feature);
            }
        }
        Ok(())
    }

    fn add_feature(&mut self, feature: ExcelUnsupportedFeature) {
        if !self.unsupported_features.contains(&feature) {
            self.unsupported_features.push(feature);
        }
    }

    pub fn entries(&self) -> &[ZipEntry] {
        &self.entries
    }
}

fn is_conventional_drawing(path: &str) -> bool {
    let lower = part_key(path);
    if !lower.starts_with("xl/drawings/") {
        return false;
    }
    let rest = &lower["xl/drawings/".len()..];
    (!rest.contains('/') && rest.ends_with(".xml"))
        || (rest.starts_with("_rels/")
            && rest.ends_with(".xml.rels")
            && rest.matches('/').count() == 1)
}

fn relationship_owner(path: &str) -> Option<(String, String)> {
    let lower = part_key(path);
    let position = lower
        .rfind("/_rels/")
        .map(|index| index + 1)
        .or_else(|| lower.starts_with("_rels/").then_some(0))?;
    let prefix = &path[..position];
    let file = &path[position + "_rels/".len()..];
    if file.contains('/') || !file.ends_with(".rels") || file == ".rels" {
        return None;
    }
    let owner_file = &file[..file.len() - ".rels".len()];
    Some((prefix.to_owned(), owner_file.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u164b::excel::zip::{ZipEntry, zip_store};

    fn archive(entries: Vec<ZipEntry>) -> Vec<u8> {
        zip_store(&entries).unwrap()
    }

    #[test]
    fn part_key_folds_ascii_only() {
        assert_eq!(part_key("XL/Ä.XML"), "xl/Ä.xml");
    }

    #[test]
    fn omits_rooted_drawing_and_its_relationships() {
        let source = archive(vec![
            ZipEntry {
                path: "_rels/root.xml.rels".into(),
                data: br#"<Relationships><Relationship Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing" Target="drawing.xml"/></Relationships>"#.to_vec(),
            },
            ZipEntry { path: "drawing.xml".into(), data: b"<wsDr><chart/></wsDr>".to_vec() },
            ZipEntry { path: "_rels/drawing.xml.rels".into(), data: b"<Relationships/>".to_vec() },
        ]);
        let mut archive = XlsxPreviewArchive::new(&source).unwrap();
        let retained = unzip(&archive.without_drawings().unwrap()).unwrap();
        assert_eq!(retained.len(), 1);
        assert_eq!(
            archive.unsupported_features,
            vec![ExcelUnsupportedFeature::Charts]
        );
    }
}
