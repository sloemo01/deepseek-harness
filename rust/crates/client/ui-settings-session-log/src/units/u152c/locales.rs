//! Static copy from the upstream client dictionaries.

pub const EN: &[(&str, &str)] = &[
    (
        "title",
        "Upload Session Log when using the official model API",
    ),
    ("description", "Help improve DeepSeek models and products."),
    ("saved", "Preference saved"),
    ("failed", "Could not save preference"),
];

pub const ZH: &[(&str, &str)] = &[
    ("title", "在使用官方模型 API 时上传 Session Log"),
    ("description", "帮助改进 DeepSeek 模型与产品"),
    ("saved", "设置已保存"),
    ("failed", "无法保存设置"),
];

pub const JA: &[(&str, &str)] = &[
    (
        "title",
        "公式モデル API 使用時にセッションログをアップロード",
    ),
    (
        "description",
        "DeepSeek のモデルと製品の改善にご協力ください。",
    ),
    ("saved", "設定を保存しました"),
    ("failed", "設定を保存できませんでした"),
];

pub const ES: &[(&str, &str)] = &[
    (
        "title",
        "Cargar registro de sesión cuando utilice el modelo oficial API",
    ),
    (
        "description",
        "Ayude a mejorar los modelos y productos DeepSeek.",
    ),
    ("saved", "Preferencia guardada"),
    ("failed", "No se pudo guardar la preferencia"),
];

pub const FR: &[(&str, &str)] = &[
    (
        "title",
        "Téléchargez le journal de session lors de l'utilisation du modèle officiel API",
    ),
    (
        "description",
        "Aidez à améliorer les modèles et produits DeepSeek.",
    ),
    ("saved", "Préférence enregistrée"),
    ("failed", "Impossible d'enregistrer la préférence"),
];

pub const DE: &[(&str, &str)] = &[
    (
        "title",
        "Laden Sie das Sitzungsprotokoll hoch, wenn Sie das offizielle Modell API verwenden",
    ),
    (
        "description",
        "Helfen Sie mit, DeepSeek-Modelle und -Produkte zu verbessern.",
    ),
    ("saved", "Präferenz gespeichert"),
    ("failed", "Präferenz konnte nicht gespeichert werden"),
];

pub const RU: &[(&str, &str)] = &[
    (
        "title",
        "Загрузить журнал сеансов при использовании официальной модели API",
    ),
    (
        "description",
        "Помогите улучшить модели и продукты DeepSeek.",
    ),
    ("saved", "Предпочтение сохранено."),
    ("failed", "Не удалось сохранить предпочтения."),
];

pub const PT: &[(&str, &str)] = &[
    (
        "title",
        "Carregar log de sessão ao usar o modelo oficial API",
    ),
    (
        "description",
        "Ajude a melhorar DeepSeek modelos e produtos.",
    ),
    ("saved", "Preferência salva"),
    ("failed", "Não foi possível salvar a preferência"),
];

/// Resolve a message using the same eight client languages and English fallback.
pub fn copy(locale: dsh_ui_prelude::Locale, key: &str) -> Option<&'static str> {
    use dsh_ui_prelude::Locale::*;
    let messages = match locale {
        En => EN,
        Zh => ZH,
        Ja => JA,
        Es => ES,
        Fr => FR,
        De => DE,
        Ru => RU,
        Pt => PT,
    };
    messages
        .iter()
        .chain(EN)
        .find_map(|&(k, v)| (k == key).then_some(v))
}
