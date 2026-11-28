//! Localized bundle metadata preserved from `locale/*.json`.
//!
//! Plugin discovery reads the title, description, and detail-document path
//! from these package assets. The decoded catalog below keeps the copy exact
//! while [`super::assets`] retains the original JSON bytes.

/// Localized metadata for the reasoning-translation bundle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BundleLocale {
    /// Language tag used by the oracle asset filename.
    pub language: &'static str,
    /// Localized bundle title.
    pub title: &'static str,
    /// Localized bundle description.
    pub description: &'static str,
    /// Package-relative detail document selected for this language.
    pub detail: &'static str,
}

/// German metadata asset (`locale/de.json`).
pub const DE: BundleLocale = BundleLocale {
    language: "de",
    title: "Maschinelle Übersetzung der Argumentation",
    description: "Übersetzt aufgeklappte „Denken Sie nach“-Zeilen, während der Agent sie schreibt, in die von Ihnen gewählte Sprache, und „Original ansehen“ wechselt zurück.",
    detail: "docs/DETAIL.md",
};

/// English metadata asset (`locale/en.json`).
pub const EN: BundleLocale = BundleLocale {
    language: "en",
    title: "Machine translation of reasoning",
    description: "Translates expanded Think rows into your chosen language as the agent writes them, and View original switches back.",
    detail: "docs/DETAIL.md",
};

/// Spanish metadata asset (`locale/es.json`).
pub const ES: BundleLocale = BundleLocale {
    language: "es",
    title: "Traducción automática de razonamiento",
    description: "Traduce las filas “pensar” expandidas al idioma que elija mientras el agente las escribe, y “Ver original” vuelve al texto original.",
    detail: "docs/DETAIL.md",
};

/// French metadata asset (`locale/fr.json`).
pub const FR: BundleLocale = BundleLocale {
    language: "fr",
    title: "Traduction automatique du raisonnement",
    description: "Traduit les lignes « Pensez » développées dans la langue de votre choix pendant que l'agent les écrit, et « Voir l'original » permet de revenir au texte d'origine.",
    detail: "docs/DETAIL.md",
};

/// Japanese metadata asset (`locale/ja.json`).
pub const JA: BundleLocale = BundleLocale {
    language: "ja",
    title: "思考内容の機械翻訳",
    description: "エージェントが書き出すのと同時に、展開された「思考」行を選択した言語に翻訳します。「原文を表示」で原文に戻せます。",
    detail: "docs/DETAIL.md",
};

/// Portuguese metadata asset (`locale/pt.json`).
pub const PT: BundleLocale = BundleLocale {
    language: "pt",
    title: "Tradução automática de raciocínio",
    description: "Traduz as linhas “Pense” expandidas para o idioma que você escolher enquanto o agente as escreve, e “Ver original” volta ao texto original.",
    detail: "docs/DETAIL.md",
};

/// Russian metadata asset (`locale/ru.json`).
pub const RU: BundleLocale = BundleLocale {
    language: "ru",
    title: "Машинный перевод рассуждений",
    description: "Переводит развёрнутые строки «Подумайте» на выбранный вами язык по мере того, как агент их пишет, а «Посмотреть оригинал» возвращает исходный текст.",
    detail: "docs/DETAIL.md",
};

/// Chinese metadata asset (`locale/zh.json`).
pub const ZH: BundleLocale = BundleLocale {
    language: "zh",
    title: "思考过程机器翻译",
    description: "智能体输出时，把展开的“思考”行翻译成你选择的语言，点击“查看原文”可切换回原文。",
    detail: "docs/DETAIL.zh.md",
};

/// Every locale asset shipped by the oracle package, in deterministic filename order.
pub const ALL: &[BundleLocale] = &[DE, EN, ES, FR, JA, PT, RU, ZH];

/// Look up one exact locale asset by its asset language tag.
pub fn get(language: &str) -> Option<BundleLocale> {
    ALL.iter().copied().find(|entry| entry.language == language)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u076a::assets;
    use dsh_prelude::serde_json::Value;

    #[test]
    fn decoded_metadata_matches_every_embedded_locale_json() {
        assert_eq!(ALL.len(), 8);
        for entry in ALL {
            let path = format!("locale/{}.json", entry.language);
            let asset = assets::get(&path).unwrap_or_else(|| panic!("missing {path}"));
            let json: Value = dsh_prelude::serde_json::from_str(asset.contents)
                .unwrap_or_else(|error| panic!("invalid {path}: {error}"));
            assert_eq!(json["meta"]["title"].as_str(), Some(entry.title), "{path}");
            assert_eq!(
                json["meta"]["description"].as_str(),
                Some(entry.description),
                "{path}"
            );
            assert_eq!(
                json["meta"]["detail"].as_str(),
                Some(entry.detail),
                "{path}"
            );
            assert!(assets::get(entry.detail).is_some(), "{path}");
        }
    }

    #[test]
    fn lookup_is_exact_and_chinese_uses_the_chinese_detail() {
        assert_eq!(get("zh"), Some(ZH));
        assert_eq!(get("en"), Some(EN));
        assert!(get("en-US").is_none());
        assert!(get("").is_none());
    }
}
