use dsh_ui_prelude::Locale;

/// Namespace registered by the skill client.
pub const NAMESPACE: &str = "skill";

/// Keys in the skill dictionary, identical across supported locales.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkillKey {
    Title,
    Running,
    Preparing,
    Failed,
    Stopped,
    Instructions,
    Inspect,
    UserOnly,
}

pub const KEYS: [&str; 8] = [
    "row.title",
    "row.running",
    "row.preparing",
    "row.failed",
    "row.stopped",
    "row.instructions",
    "row.inspect",
    "menu.userOnly",
];

/// All eight dictionaries, in key order.
pub const DICTIONARIES: &[(Locale, [&str; 8])] = &[
    (
        Locale::Zh,
        [
            "加载技能",
            "正在加载 skill",
            "准备加载技能",
            "skill 加载失败",
            "skill 加载已中止",
            "说明",
            "查看",
            "仅用户",
        ],
    ),
    (
        Locale::En,
        [
            "Skill",
            "Loading skill",
            "Preparing to load a skill",
            "Skill load failed",
            "Skill load stopped",
            "Instructions",
            "Inspect",
            "user-only",
        ],
    ),
    (
        Locale::Ja,
        [
            "スキル",
            "スキルを読み込み中",
            "スキルの読み込みを準備中",
            "スキルの読み込みに失敗しました",
            "スキルの読み込みが停止しました",
            "手順",
            "詳細を確認",
            "ユーザー専用",
        ],
    ),
    (
        Locale::Es,
        [
            "Habilidad",
            "Habilidad de carga",
            "Preparándose para cargar una habilidad",
            "La carga de habilidades falló",
            "Carga de habilidades detenida",
            "Instrucciones",
            "inspeccionar",
            "solo usuario",
        ],
    ),
    (
        Locale::Fr,
        [
            "Compétence",
            "Compétence de chargement",
            "Préparation du chargement d’une compétence",
            "Échec du chargement des compétences",
            "Chargement de compétences arrêté",
            "Instructions",
            "Inspecter",
            "utilisateur uniquement",
        ],
    ),
    (
        Locale::De,
        [
            "Geschicklichkeit",
            "Ladefähigkeit",
            "Das Laden eines Skills wird vorbereitet",
            "Das Laden des Skills ist fehlgeschlagen",
            "Das Laden der Fertigkeiten wurde gestoppt",
            "Anweisungen",
            "Inspizieren",
            "Nur für Benutzer",
        ],
    ),
    (
        Locale::Ru,
        [
            "Навык",
            "Навык загрузки",
            "Подготовка к загрузке навыка",
            "Не удалось загрузить навык",
            "Загрузка навыков остановлена",
            "Инструкции",
            "Осмотреть",
            "только для пользователей",
        ],
    ),
    (
        Locale::Pt,
        [
            "Habilidade",
            "Habilidade de carregamento",
            "Preparando-se para carregar uma habilidade",
            "Falha no carregamento da habilidade",
            "Carga de habilidade interrompida",
            "Instruções",
            "Inspecionar",
            "somente usuário",
        ],
    ),
];

/// Resolve a skill key in the current UI language.
pub fn message(locale: Locale, key: SkillKey) -> &'static str {
    DICTIONARIES
        .iter()
        .find(|(language, _)| *language == locale)
        .map_or_else(
            || DICTIONARIES[1].1[key as usize],
            |(_, copy)| copy[key as usize],
        )
}
