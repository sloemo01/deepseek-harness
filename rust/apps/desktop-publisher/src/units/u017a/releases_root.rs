use std::path::Path;

use dsh_prelude::anyhow::{Result, anyhow};

use crate::units::u017a::types::Environment;

/// Resolve the persistent release root without assuming a particular user's home directory.
pub fn desktop_releases_root(env: &Environment) -> Result<String> {
    let configured = env
        .get("DSH_PACKAGING_CONFIG_DIR")
        .filter(|value| !value.is_empty())
        .ok_or_else(|| anyhow!("desktop retention: DSH_PACKAGING_CONFIG_DIR is required"))?;
    let root = env
        .get("DSH_DESKTOP_RELEASES_DIR")
        .filter(|value| !value.is_empty())
        .cloned()
        .unwrap_or_else(|| {
            Path::new(configured)
                .parent()
                .unwrap_or(Path::new("/"))
                .join("releases")
                .to_string_lossy()
                .to_string()
        });
    if !Path::new(configured).is_absolute() || !Path::new(&root).is_absolute() {
        return Err(anyhow!(
            "desktop retention: machine directories must be absolute"
        ));
    }
    Ok(root)
}
