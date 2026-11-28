//! Static package assets preserved byte-for-byte from the TypeScript bundle.
//!
//! These assets drive plugin cards, detail pages, localized metadata, and the
//! composition patch. Keeping their bytes in the migration crate lets native
//! integration serve the same content without a Node package runtime.

macro_rules! include_package_asset {
    ($path:literal) => {
        include_bytes!(concat!("package/", $path))
    };
}

/// One static asset shipped in or consumed from the TypeScript package.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PackageAsset {
    /// Asset path relative to the package root.
    pub path: &'static str,
    /// Exact asset bytes.
    pub bytes: &'static [u8],
}

/// Static assets required for bundle admission, plugin metadata, localized
/// detail presentation, and byte-exact patch composition.
pub const PACKAGE_ASSETS: &[PackageAsset] = &[
    PackageAsset {
        path: "package.json",
        bytes: include_package_asset!("package.json"),
    },
    PackageAsset {
        path: "cordis.patch.yml",
        bytes: include_package_asset!("cordis.patch.yml"),
    },
    PackageAsset {
        path: "icon.svg",
        bytes: include_package_asset!("icon.svg"),
    },
    PackageAsset {
        path: "locale/de.json",
        bytes: include_package_asset!("locale/de.json"),
    },
    PackageAsset {
        path: "locale/en.json",
        bytes: include_package_asset!("locale/en.json"),
    },
    PackageAsset {
        path: "locale/es.json",
        bytes: include_package_asset!("locale/es.json"),
    },
    PackageAsset {
        path: "locale/fr.json",
        bytes: include_package_asset!("locale/fr.json"),
    },
    PackageAsset {
        path: "locale/ja.json",
        bytes: include_package_asset!("locale/ja.json"),
    },
    PackageAsset {
        path: "locale/pt.json",
        bytes: include_package_asset!("locale/pt.json"),
    },
    PackageAsset {
        path: "locale/ru.json",
        bytes: include_package_asset!("locale/ru.json"),
    },
    PackageAsset {
        path: "locale/zh.json",
        bytes: include_package_asset!("locale/zh.json"),
    },
    PackageAsset {
        path: "docs/DETAIL.md",
        bytes: include_package_asset!("docs/DETAIL.md"),
    },
    PackageAsset {
        path: "docs/DETAIL.zh.md",
        bytes: include_package_asset!("docs/DETAIL.zh.md"),
    },
    PackageAsset {
        path: "docs/preview.svg",
        bytes: include_package_asset!("docs/preview.svg"),
    },
    PackageAsset {
        path: "docs/preview.zh.svg",
        bytes: include_package_asset!("docs/preview.zh.svg"),
    },
];

/// Look up a static package asset by its exact package-relative path.
pub fn asset(path: &str) -> Option<&'static [u8]> {
    PACKAGE_ASSETS
        .iter()
        .find(|asset| asset.path == path)
        .map(|asset| asset.bytes)
}
