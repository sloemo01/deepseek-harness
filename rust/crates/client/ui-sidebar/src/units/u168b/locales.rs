//! Locale bundles for the left sidebar (`sidebar`).

use dsh_ui_prelude::Locale;

pub const KEYS: [&str; 10] = [
    "panels.unpinTooltip",
    "panels.unpin",
    "session.new",
    "session.new.label",
    "toggle.open",
    "toggle.collapse",
    "panels.label",
    "navigation.label",
    "panels.more",
    "version.copied",
];

pub fn lookup(locale: Locale, key: &str) -> Option<&'static str> {
    Some(match locale {
        Locale::En => match key {
            "panels.unpinTooltip" => "Unpin from left sidebar",
            "panels.unpin" => "Unpin {name} from sidebar",
            "session.new" => "New Session",
            "session.new.label" => "New session",
            "toggle.open" => "Open sidebar",
            "toggle.collapse" => "Collapse sidebar",
            "panels.label" => "Global panels",
            "navigation.label" => "Navigation",
            "panels.more" => "More",
            "version.copied" => "Version copied",
            _ => return None,
        },
        Locale::Zh => match key {
            "panels.unpinTooltip" => "从左侧栏取消固定",
            "panels.unpin" => "从侧边栏取消固定{name}",
            "session.new" => "新会话",
            "session.new.label" => "新建会话",
            "toggle.open" => "打开侧边栏",
            "toggle.collapse" => "收起侧边栏",
            "panels.label" => "全局面板",
            "navigation.label" => "导航",
            "panels.more" => "更多",
            "version.copied" => "版本号复制成功",
            _ => return None,
        },
        Locale::Ja => match key {
            "panels.unpinTooltip" => "左サイドバーから固定解除",
            "panels.unpin" => "{name}をサイドバーから固定解除",
            "session.new" => "新規セッション",
            "session.new.label" => "新規セッション",
            "toggle.open" => "サイドバーを開く",
            "toggle.collapse" => "サイドバーを折りたたむ",
            "panels.label" => "グローバルパネル",
            "navigation.label" => "ナビゲーション",
            "panels.more" => "その他",
            "version.copied" => "バージョンをコピーしました",
            _ => return None,
        },
        Locale::Es => match key {
            "panels.unpinTooltip" => "Desanclar de la barra lateral izquierda",
            "panels.unpin" => "Desfijar {name} de la barra lateral",
            "session.new" => "Nueva sesión",
            "session.new.label" => "Nueva sesión",
            "toggle.open" => "Abrir barra lateral",
            "toggle.collapse" => "Contraer barra lateral",
            "panels.label" => "Paneles globales",
            "navigation.label" => "Navegación",
            "panels.more" => "Más",
            "version.copied" => "Versión copiada",
            _ => return None,
        },
        Locale::Fr => match key {
            "panels.unpinTooltip" => "Retirer l'épingle de la barre latérale gauche",
            "panels.unpin" => "Désépingler {name} de la barre latérale",
            "session.new" => "Nouvelle séance",
            "session.new.label" => "Nouvelle séance",
            "toggle.open" => "Ouvrir la barre latérale",
            "toggle.collapse" => "Réduire la barre latérale",
            "panels.label" => "Panneaux globaux",
            "navigation.label" => "Navigation",
            "panels.more" => "Plus",
            "version.copied" => "Version copiée",
            _ => return None,
        },
        Locale::De => match key {
            "panels.unpinTooltip" => "Von der linken Seitenleiste lösen",
            "panels.unpin" => "{name} von der Seitenleiste lösen",
            "session.new" => "Neue Sitzung",
            "session.new.label" => "Neue Sitzung",
            "toggle.open" => "Seitenleiste öffnen",
            "toggle.collapse" => "Seitenleiste einklappen",
            "panels.label" => "Globale Bereiche",
            "navigation.label" => "Navigation",
            "panels.more" => "Mehr",
            "version.copied" => "Version kopiert",
            _ => return None,
        },
        Locale::Ru => match key {
            "panels.unpinTooltip" => "Открепить от левой боковой панели",
            "panels.unpin" => "Открепить {name} от боковой панели",
            "session.new" => "Новая сессия",
            "session.new.label" => "Новая сессия",
            "toggle.open" => "Открыть боковую панель",
            "toggle.collapse" => "Свернуть боковую панель",
            "panels.label" => "Глобальные панели",
            "navigation.label" => "Навигация",
            "panels.more" => "Ещё",
            "version.copied" => "Версия скопирована",
            _ => return None,
        },
        Locale::Pt => match key {
            "panels.unpinTooltip" => "Soltar da barra lateral esquerda",
            "panels.unpin" => "Desafixar {name} da barra lateral",
            "session.new" => "Nova sessão",
            "session.new.label" => "Nova sessão",
            "toggle.open" => "Abrir barra lateral",
            "toggle.collapse" => "Recolher barra lateral",
            "panels.label" => "Painéis globais",
            "navigation.label" => "Navegação",
            "panels.more" => "Mais",
            "version.copied" => "Versão copiada",
            _ => return None,
        },
    })
}

/// One locale dictionary row in the exact `sidebar` namespace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocaleRow {
    pub locale: Locale,
    pub key: &'static str,
    pub value: &'static str,
}

/// Flatten all eight dictionaries for host registration. Iteration is locale
/// registration order from the source object literal: zh, en, ja, es, fr, de, ru, pt.
pub fn dictionary_rows() -> Vec<LocaleRow> {
    let mut rows = Vec::with_capacity(KEYS.len() * 8);
    for locale in [
        Locale::Zh,
        Locale::En,
        Locale::Ja,
        Locale::Es,
        Locale::Fr,
        Locale::De,
        Locale::Ru,
        Locale::Pt,
    ] {
        for key in KEYS {
            if let Some(value) = lookup(locale, key) {
                rows.push(LocaleRow { locale, key, value });
            }
        }
    }
    rows
}

/// Shared `common` namespace fallback consulted after a sidebar-namespace miss.
pub fn common_lookup(locale: Locale, key: &str) -> Option<&'static str> {
    if key != "brand.localBuild" {
        return None;
    }
    Some(match locale {
        Locale::En => "DSH Local Build",
        Locale::Zh => "DSH 本地构建",
        Locale::Ja => "DSHローカルビルド",
        Locale::Es => "Compilación local de DSH",
        Locale::Fr => "Version locale de DSH",
        Locale::De => "Lokaler DSH-Build",
        Locale::Ru => "Локальная сборка DSH",
        Locale::Pt => "Versão local do DSH",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_declared_key_exists_in_every_locale() {
        for key in KEYS {
            for locale in [
                Locale::En,
                Locale::Zh,
                Locale::Ja,
                Locale::Es,
                Locale::Fr,
                Locale::De,
                Locale::Ru,
                Locale::Pt,
            ] {
                assert!(lookup(locale, key).is_some(), "{locale:?} missing {key}");
            }
        }
    }

    #[test]
    fn flattened_dictionaries_follow_source_locale_registration_order() {
        let rows = dictionary_rows();
        assert_eq!(rows.len(), 80);
        assert_eq!(rows[0].locale, Locale::Zh);
        assert_eq!(rows[0].key, "panels.unpinTooltip");
        assert_eq!(rows[10].locale, Locale::En);
        assert_eq!(rows[70].locale, Locale::Pt);
    }

    #[test]
    fn exact_representative_copy() {
        assert_eq!(lookup(Locale::En, "panels.more"), Some("More"));
        assert_eq!(lookup(Locale::Zh, "session.new"), Some("新会话"));
        assert_eq!(
            common_lookup(Locale::Fr, "brand.localBuild"),
            Some("Version locale de DSH")
        );
        assert_eq!(common_lookup(Locale::En, "other"), None);
    }
}
