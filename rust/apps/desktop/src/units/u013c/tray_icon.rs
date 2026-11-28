//! Windows tray icon rasterization and ICO packaging.

use std::io::Cursor;

use dsh_prelude::anyhow::{Result, anyhow, bail, ensure};

/// Bitmap edge lengths bundled in the tray icon: 16 px at 100% through 400% display scale.
pub const TRAY_ICON_SIZES: [u32; 7] = [16, 20, 24, 32, 40, 48, 64];
const SOURCE_EDGE: u32 = 1024;
const PNG_SIGNATURE: [u8; 8] = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
const ICON_DIRECTORY_BYTES: usize = 6;
const ICON_ENTRY_BYTES: usize = 16;

/// One bitmap of an icon file. `png` is a complete PNG stream.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IcoEntry {
    pub size: u32,
    pub png: Vec<u8>,
}

fn read_u16_le(bytes: &[u8], at: usize) -> Result<u16> {
    let slice = bytes
        .get(at..at + 2)
        .ok_or_else(|| anyhow!("tray icon: not an ICO file"))?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32_le(bytes: &[u8], at: usize) -> Result<u32> {
    let slice = bytes
        .get(at..at + 4)
        .ok_or_else(|| anyhow!("tray icon: not an ICO file"))?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_u32_be(bytes: &[u8], at: usize) -> Result<u32> {
    let slice = bytes
        .get(at..at + 4)
        .ok_or_else(|| anyhow!("tray icon: bitmap is not a PNG stream"))?;
    Ok(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

/// Read a PNG stream's IHDR pixel dimensions.
pub fn png_dimensions(png: &[u8]) -> Result<(u32, u32)> {
    ensure!(
        png.len() >= 24 && png[..PNG_SIGNATURE.len()] == PNG_SIGNATURE,
        "tray icon: bitmap is not a PNG stream"
    );
    Ok((read_u32_be(png, 16)?, read_u32_be(png, 20)?))
}

/// Pack PNG bitmaps into one Windows Vista-style ICO file.
pub fn pack_ico(entries: &[IcoEntry]) -> Result<Vec<u8>> {
    ensure!(
        entries.len() <= usize::from(u16::MAX),
        "tray icon: too many bitmaps"
    );
    let mut header = vec![0_u8; ICON_DIRECTORY_BYTES + ICON_ENTRY_BYTES * entries.len()];
    header[2..4].copy_from_slice(&1_u16.to_le_bytes());
    header[4..6].copy_from_slice(&(entries.len() as u16).to_le_bytes());
    let mut offset = header.len() as u32;
    let mut payload = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        ensure!(
            (1..=256).contains(&entry.size),
            "tray icon: unsupported bitmap edge {}",
            entry.size
        );
        let (width, height) = png_dimensions(&entry.png)?;
        ensure!(
            width == entry.size && height == entry.size,
            "tray icon: bitmap {} is {}x{}, expected {}",
            index,
            width,
            height,
            entry.size
        );
        let at = ICON_DIRECTORY_BYTES + ICON_ENTRY_BYTES * index;
        let edge = (entry.size % 256) as u8;
        header[at] = edge;
        header[at + 1] = edge;
        header[at + 2] = 0;
        header[at + 3] = 0;
        header[at + 4..at + 6].copy_from_slice(&1_u16.to_le_bytes());
        header[at + 6..at + 8].copy_from_slice(&32_u16.to_le_bytes());
        header[at + 8..at + 12].copy_from_slice(&(entry.png.len() as u32).to_le_bytes());
        header[at + 12..at + 16].copy_from_slice(&offset.to_le_bytes());
        offset = offset
            .checked_add(entry.png.len() as u32)
            .ok_or_else(|| anyhow!("tray icon: ICO is too large"))?;
        payload.extend_from_slice(&entry.png);
    }
    header.extend_from_slice(&payload);
    Ok(header)
}

/// Read PNG-compressed bitmaps out of one ICO file in directory order.
pub fn unpack_ico(ico: &[u8]) -> Result<Vec<IcoEntry>> {
    if ico.len() < ICON_DIRECTORY_BYTES || read_u16_le(ico, 0)? != 0 || read_u16_le(ico, 2)? != 1 {
        bail!("tray icon: not an ICO file");
    }
    let count = usize::from(read_u16_le(ico, 4)?);
    ensure!(
        ico.len() >= ICON_DIRECTORY_BYTES + count * ICON_ENTRY_BYTES,
        "tray icon: not an ICO file"
    );
    let mut entries = Vec::with_capacity(count);
    for index in 0..count {
        let at = ICON_DIRECTORY_BYTES + ICON_ENTRY_BYTES * index;
        let declared = ico[at];
        let size = if declared == 0 {
            256
        } else {
            u32::from(declared)
        };
        let length = read_u32_le(ico, at + 8)? as usize;
        let offset = read_u32_le(ico, at + 12)? as usize;
        let png = ico
            .get(offset..offset.saturating_add(length))
            .filter(|slice| slice.len() == length)
            .ok_or_else(|| anyhow!("tray icon: not an ICO file"))?
            .to_vec();
        let (width, height) = png_dimensions(&png)?;
        ensure!(
            width == size && height == size,
            "tray icon: entry {} declares {} but holds {}x{}",
            index,
            size,
            width,
            height
        );
        entries.push(IcoEntry { size, png });
    }
    Ok(entries)
}

/// Rasterize the vector source at each tray edge. The glyph enlargement is the
/// exact transform inserted by the TypeScript build script around the tile center.
pub fn render_tray_icon_entries(svg: &[u8], sizes: &[u32]) -> Result<Vec<IcoEntry>> {
    let source = std::str::from_utf8(svg)?;
    let glyph = "<g id=\"tray-glyph\"";
    ensure!(
        source.contains(glyph),
        "tray icon: SVG requires a tray-glyph group"
    );
    let tray = source.replacen(
        glyph,
        &format!("{glyph} transform=\"translate(552 544) scale(1.2) translate(-552 -544)\""),
        1,
    );
    let mut entries = Vec::with_capacity(sizes.len());
    for &size in sizes {
        let mut options = usvg::Options::default();
        options.fontdb_mut().load_system_fonts();
        let tree = usvg::Tree::from_str(&tray, &options)?;
        let mut pixmap = tiny_skia::Pixmap::new(size, size)
            .ok_or_else(|| anyhow!("tray icon: unsupported bitmap edge {size}"))?;
        let scale = size as f32 / SOURCE_EDGE as f32;
        resvg::render(
            &tree,
            tiny_skia::Transform::from_scale(scale, scale),
            &mut pixmap.as_mut(),
        );
        let image = image::RgbaImage::from_raw(size, size, pixmap.data().to_vec())
            .ok_or_else(|| anyhow!("tray icon: raster size mismatch"))?;
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)?;
        entries.push(IcoEntry { size, png });
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png_stub(width: u32, height: u32) -> Vec<u8> {
        let mut png = vec![0_u8; 33];
        png[..8].copy_from_slice(&PNG_SIGNATURE);
        png[8..12].copy_from_slice(&13_u32.to_be_bytes());
        png[12..16].copy_from_slice(b"IHDR");
        png[16..20].copy_from_slice(&width.to_be_bytes());
        png[20..24].copy_from_slice(&height.to_be_bytes());
        png
    }

    #[test]
    fn packs_and_unpacks_vista_png_entries() {
        let entries = vec![
            IcoEntry {
                size: 16,
                png: png_stub(16, 16),
            },
            IcoEntry {
                size: 256,
                png: png_stub(256, 256),
            },
        ];
        let ico = pack_ico(&entries).unwrap();
        assert_eq!(u16::from_le_bytes([ico[2], ico[3]]), 1);
        assert_eq!(u16::from_le_bytes([ico[4], ico[5]]), 2);
        assert_eq!((ico[6 + 16], ico[6 + 17]), (0, 0));
        assert_eq!(unpack_ico(&ico).unwrap(), entries);
    }

    #[test]
    fn rejects_mismatched_or_unsafe_bitmaps() {
        assert!(
            pack_ico(&[IcoEntry {
                size: 16,
                png: png_stub(24, 24)
            }])
            .unwrap_err()
            .to_string()
            .contains("is 24x24, expected 16")
        );
        assert!(
            pack_ico(&[IcoEntry {
                size: 512,
                png: png_stub(512, 512)
            }])
            .unwrap_err()
            .to_string()
            .contains("unsupported bitmap edge 512")
        );
        assert!(
            unpack_ico(b"BM")
                .unwrap_err()
                .to_string()
                .contains("not an ICO file")
        );
        let mut forged = pack_ico(&[IcoEntry {
            size: 16,
            png: png_stub(16, 16),
        }])
        .unwrap();
        forged[6] = 20;
        assert!(
            unpack_ico(&forged)
                .unwrap_err()
                .to_string()
                .contains("declares 20 but holds 16x16")
        );
    }
}
