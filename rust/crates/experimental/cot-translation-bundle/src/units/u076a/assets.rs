//! Static presentation assets shipped by the TypeScript bundle package.
//!
//! The oracle package exports its icon, locale metadata, and detail documents
//! as files. The native rewrite embeds the same bytes so bundle discovery and
//! detail rendering do not depend on a JavaScript package installation.

/// One package-relative asset and its exact UTF-8 contents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PackageAsset {
    /// Slash-separated path relative to the oracle package root.
    pub path: &'static str,
    /// Exact file contents, including final newlines.
    pub contents: &'static str,
}

/// Exact contents of `icon.svg`.
pub const ICON_SVG: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../../packages/experimental/cot-translation-bundle/icon.svg"
));

/// Exact contents of `locale/de.json`.
pub const LOCALE_DE_JSON: &str = r##"{
  "meta": {
    "title": "Maschinelle Übersetzung der Argumentation",
    "description": "Übersetzt aufgeklappte „Denken Sie nach“-Zeilen, während der Agent sie schreibt, in die von Ihnen gewählte Sprache, und „Original ansehen“ wechselt zurück.",
    "detail": "docs/DETAIL.md"
  }
}
"##;

/// Exact contents of `locale/en.json`.
pub const LOCALE_EN_JSON: &str = r##"{
  "meta": {
    "title": "Machine translation of reasoning",
    "description": "Translates expanded Think rows into your chosen language as the agent writes them, and View original switches back.",
    "detail": "docs/DETAIL.md"
  }
}
"##;

/// Exact contents of `locale/es.json`.
pub const LOCALE_ES_JSON: &str = r##"{
  "meta": {
    "title": "Traducción automática de razonamiento",
    "description": "Traduce las filas “pensar” expandidas al idioma que elija mientras el agente las escribe, y “Ver original” vuelve al texto original.",
    "detail": "docs/DETAIL.md"
  }
}
"##;

/// Exact contents of `locale/fr.json`.
pub const LOCALE_FR_JSON: &str = r##"{
  "meta": {
    "title": "Traduction automatique du raisonnement",
    "description": "Traduit les lignes « Pensez » développées dans la langue de votre choix pendant que l'agent les écrit, et « Voir l'original » permet de revenir au texte d'origine.",
    "detail": "docs/DETAIL.md"
  }
}
"##;

/// Exact contents of `locale/ja.json`.
pub const LOCALE_JA_JSON: &str = r##"{
  "meta": {
    "title": "思考内容の機械翻訳",
    "description": "エージェントが書き出すのと同時に、展開された「思考」行を選択した言語に翻訳します。「原文を表示」で原文に戻せます。",
    "detail": "docs/DETAIL.md"
  }
}
"##;

/// Exact contents of `locale/pt.json`.
pub const LOCALE_PT_JSON: &str = r##"{
  "meta": {
    "title": "Tradução automática de raciocínio",
    "description": "Traduz as linhas “Pense” expandidas para o idioma que você escolher enquanto o agente as escreve, e “Ver original” volta ao texto original.",
    "detail": "docs/DETAIL.md"
  }
}
"##;

/// Exact contents of `locale/ru.json`.
pub const LOCALE_RU_JSON: &str = r##"{
  "meta": {
    "title": "Машинный перевод рассуждений",
    "description": "Переводит развёрнутые строки «Подумайте» на выбранный вами язык по мере того, как агент их пишет, а «Посмотреть оригинал» возвращает исходный текст.",
    "detail": "docs/DETAIL.md"
  }
}
"##;

/// Exact contents of `locale/zh.json`.
pub const LOCALE_ZH_JSON: &str = r##"{
  "meta": {
    "title": "思考过程机器翻译",
    "description": "智能体输出时，把展开的“思考”行翻译成你选择的语言，点击“查看原文”可切换回原文。",
    "detail": "docs/DETAIL.zh.md"
  }
}
"##;

/// Exact contents of `docs/DETAIL.md`.
pub const DETAIL_MARKDOWN: &str = r##"![An expanded Think row translated from Chinese into English, with a View original button](preview.svg)
"##;

/// Exact contents of `docs/DETAIL.zh.md`.
pub const DETAIL_ZH_MARKDOWN: &str = r##"![展开的思考行从英文翻译成中文，并显示“查看原文”按钮](preview.zh.svg)
"##;

/// Exact contents of `docs/preview.svg`.
pub const PREVIEW_SVG: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../../packages/experimental/cot-translation-bundle/docs/preview.svg"
));

/// Exact contents of `docs/preview.zh.svg`.
pub const PREVIEW_ZH_SVG: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../../packages/experimental/cot-translation-bundle/docs/preview.zh.svg"
));

/// Every presentation asset exported or consumed by the oracle package.
pub const PRESENTATION_ASSETS: &[PackageAsset] = &[
    PackageAsset {
        path: "icon.svg",
        contents: ICON_SVG,
    },
    PackageAsset {
        path: "locale/de.json",
        contents: LOCALE_DE_JSON,
    },
    PackageAsset {
        path: "locale/en.json",
        contents: LOCALE_EN_JSON,
    },
    PackageAsset {
        path: "locale/es.json",
        contents: LOCALE_ES_JSON,
    },
    PackageAsset {
        path: "locale/fr.json",
        contents: LOCALE_FR_JSON,
    },
    PackageAsset {
        path: "locale/ja.json",
        contents: LOCALE_JA_JSON,
    },
    PackageAsset {
        path: "locale/pt.json",
        contents: LOCALE_PT_JSON,
    },
    PackageAsset {
        path: "locale/ru.json",
        contents: LOCALE_RU_JSON,
    },
    PackageAsset {
        path: "locale/zh.json",
        contents: LOCALE_ZH_JSON,
    },
    PackageAsset {
        path: "docs/DETAIL.md",
        contents: DETAIL_MARKDOWN,
    },
    PackageAsset {
        path: "docs/DETAIL.zh.md",
        contents: DETAIL_ZH_MARKDOWN,
    },
    PackageAsset {
        path: "docs/preview.svg",
        contents: PREVIEW_SVG,
    },
    PackageAsset {
        path: "docs/preview.zh.svg",
        contents: PREVIEW_ZH_SVG,
    },
];

/// Look up one exact package-relative presentation asset path.
pub fn get(path: &str) -> Option<PackageAsset> {
    PRESENTATION_ASSETS
        .iter()
        .copied()
        .find(|asset| asset.path == path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_detail_markdown_image_is_a_shipped_asset() {
        for (markdown, image) in [
            (DETAIL_MARKDOWN, "docs/preview.svg"),
            (DETAIL_ZH_MARKDOWN, "docs/preview.zh.svg"),
        ] {
            let referenced = markdown
                .strip_prefix("![")
                .and_then(|rest| rest.split_once("]("))
                .and_then(|(_, rest)| rest.strip_suffix(")\n"));
            assert_eq!(referenced, Some(&image[5..]));
            assert!(get(image).is_some(), "{image}");
        }
    }

    #[test]
    fn asset_paths_are_unique_and_exactly_resolved() {
        assert_eq!(PRESENTATION_ASSETS.len(), 13);
        assert_eq!(ICON_SVG.len(), 1139);
        assert_eq!(PREVIEW_SVG.len(), 103_971);
        assert_eq!(PREVIEW_ZH_SVG.len(), 89_701);
        for (index, asset) in PRESENTATION_ASSETS.iter().enumerate() {
            assert!(!asset.contents.is_empty(), "{}", asset.path);
            assert_eq!(get(asset.path), Some(*asset));
            assert!(
                PRESENTATION_ASSETS[..index]
                    .iter()
                    .all(|prior| prior.path != asset.path),
                "{}",
                asset.path
            );
        }
        assert!(get("docs/../icon.svg").is_none());
    }
}
