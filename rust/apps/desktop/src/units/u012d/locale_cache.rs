//! Last confirmed shell language, available even when the Host cannot start.

use std::fs;
use std::io;
use std::path::Path;

use super::types::{DesktopLocaleId, resolve_desktop_locale_id};

/// Read the last confirmed canonical locale id. Missing files are quiet;
/// malformed or unreadable files fall back without changing the active locale.
pub fn read_desktop_locale_cache(user_data: &Path) -> Option<DesktopLocaleId> {
    let path = user_data.join("desktop").join("locale-cache");
    match fs::read_to_string(&path) {
        Ok(raw) => {
            let value = raw.trim();
            let locale = resolve_desktop_locale_id(value);
            if locale.as_str() == value {
                Some(locale)
            } else {
                eprintln!(
                    "desktop locale cache: using system language because the cache could not be read: expected a canonical Desktop locale id"
                );
                None
            }
        }
        Err(error) => {
            if error.kind() != io::ErrorKind::NotFound {
                eprintln!(
                    "desktop locale cache: using system language because the cache could not be read: {error}"
                );
            }
            None
        }
    }
}

/// Remember a confirmed language with a private desktop directory and file.
pub fn write_desktop_locale_cache(user_data: &Path, locale: DesktopLocaleId) {
    let result = (|| -> io::Result<()> {
        let directory = user_data.join("desktop");
        fs::create_dir_all(&directory)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))?;
        }
        let path = directory.join("locale-cache");
        fs::write(&path, format!("{locale}\n"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        }
        Ok(())
    })();
    if let Err(error) = result {
        eprintln!(
            "desktop locale cache: language could not be saved for the next startup: {error}"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_accepts_only_canonical_ids() {
        let root = std::env::temp_dir().join(format!("dsh-locale-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        write_desktop_locale_cache(&root, DesktopLocaleId::ZhCn);
        assert_eq!(
            read_desktop_locale_cache(&root),
            Some(DesktopLocaleId::ZhCn)
        );
        fs::write(root.join("desktop/locale-cache"), "zh\n").unwrap();
        assert_eq!(read_desktop_locale_cache(&root), None);
        let _ = fs::remove_dir_all(&root);
    }
}
