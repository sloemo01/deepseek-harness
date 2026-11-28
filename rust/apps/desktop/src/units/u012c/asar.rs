//! Minimal native ASAR reader used by archive verification and Windows unpack checks.

use crate::units::u012b::common::*;
use dsh_prelude::{anyhow::bail, serde_json::Value};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug)]
pub struct AsarNode {
    pub size: Option<u64>,
    pub offset: Option<u64>,
    pub executable: bool,
    pub unpacked: bool,
    pub link: Option<String>,
    pub files: Option<BTreeMap<String, AsarNode>>,
}

impl AsarNode {
    fn from_value(value: &Value) -> Result<Self> {
        let object = value
            .as_object()
            .ok_or_else(|| dsh_prelude::anyhow::anyhow!("invalid ASAR node"))?;
        let files = object
            .get("files")
            .and_then(Value::as_object)
            .map(|children| {
                children
                    .iter()
                    .map(|(name, child)| {
                        AsarNode::from_value(child).map(|child| (name.clone(), child))
                    })
                    .collect::<Result<BTreeMap<_, _>>>()
            })
            .transpose()?;
        Ok(Self {
            size: object.get("size").and_then(Value::as_u64),
            offset: object
                .get("offset")
                .and_then(Value::as_str)
                .and_then(|value| value.parse().ok()),
            executable: object
                .get("executable")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            unpacked: object
                .get("unpacked")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            link: object
                .get("link")
                .and_then(Value::as_str)
                .map(str::to_owned),
            files,
        })
    }
}

pub struct AsarArchive {
    pub path: PathBuf,
    bytes: Vec<u8>,
    header_size: usize,
    pub root: AsarNode,
}

impl AsarArchive {
    pub fn read(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        let bytes = fs::read(&path)?;
        if bytes.len() < 16 {
            bail!("Unable to read header");
        }
        if u32::from_le_bytes(bytes[0..4].try_into()?) != 4 {
            bail!("Unable to read header size");
        }
        let header_size = u32::from_le_bytes(bytes[4..8].try_into()?) as usize;
        if header_size < 8 || bytes.len() < 8 + header_size {
            bail!("Unable to read header");
        }
        let header_pickle = &bytes[8..8 + header_size];
        let payload_size = u32::from_le_bytes(header_pickle[0..4].try_into()?) as usize;
        let json_length = u32::from_le_bytes(header_pickle[4..8].try_into()?) as usize;
        if payload_size < 4 + json_length || header_pickle.len() < 8 + json_length {
            bail!("Unable to read header");
        }
        let json_start = 8;
        let json_end = json_start + json_length;
        let header: Value =
            dsh_prelude::serde_json::from_slice(&header_pickle[json_start..json_end])?;
        // ASAR file payloads begin immediately after the outer size pickle and
        // the complete inner header pickle.
        Ok(Self {
            path,
            bytes,
            header_size,
            root: AsarNode::from_value(&header)?,
        })
    }

    pub fn get_file(&self, path: &str, follow_links: bool) -> Result<&AsarNode> {
        let mut node = &self.root;
        let parts: Vec<_> = path
            .split('/')
            .filter(|part| !part.is_empty() && *part != ".")
            .collect();
        for (index, part) in parts.iter().enumerate() {
            let files = node
                .files
                .as_ref()
                .ok_or_else(|| dsh_prelude::anyhow::anyhow!("Cannot find node for path: {path}"))?;
            node = files
                .get(*part)
                .ok_or_else(|| dsh_prelude::anyhow::anyhow!("Cannot find node for path: {path}"))?;
            if follow_links && node.link.is_some() && index + 1 == parts.len() {
                return Err(dsh_prelude::anyhow::anyhow!(
                    "ASAR link resolution is not supported in this context"
                ));
            }
        }
        Ok(node)
    }

    pub fn read_file(&self, path: &str) -> Result<Vec<u8>> {
        let node = self.get_file(path, true)?;
        let size = node.size.unwrap_or(0) as usize;
        if node.unpacked {
            return Ok(fs::read(self.path.with_extension("asar.unpacked").join(path))?.into());
        }
        let offset = 8 + self.header_size + node.offset.unwrap_or(0) as usize;
        let end = offset
            .checked_add(size)
            .ok_or_else(|| dsh_prelude::anyhow::anyhow!("invalid ASAR file extent"))?;
        if end > self.bytes.len() {
            bail!("invalid ASAR file extent");
        }
        Ok(self.bytes[offset..end].to_vec())
    }

    pub fn read_file_node(&self, path: &str, node: &AsarNode) -> Result<Vec<u8>> {
        let size = node.size.unwrap_or(0) as usize;
        if node.unpacked {
            return Ok(fs::read(self.path.with_extension("asar.unpacked").join(path))?.into());
        }
        let offset = 8 + self.header_size + node.offset.unwrap_or(0) as usize;
        let end = offset
            .checked_add(size)
            .ok_or_else(|| dsh_prelude::anyhow::anyhow!("invalid ASAR file extent"))?;
        if end > self.bytes.len() {
            bail!("invalid ASAR file extent");
        }
        Ok(self.bytes[offset..end].to_vec())
    }
}

pub fn unpacked_path(archive: &Path, portable_path: &str) -> PathBuf {
    let unpacked = archive.with_file_name(format!(
        "{}.unpacked",
        archive.file_name().unwrap_or_default().to_string_lossy()
    ));
    let mut output = unpacked;
    for part in portable_path.split('/') {
        output.push(part);
    }
    output
}
