use dsh_ui_prelude::Locale;

/// Exact dictionary lookup without fallback; every production key is present in
/// every locale, while missing keys stay visible to registration tests.
pub fn lookup(locale: Locale, key: &str) -> Option<&'static str> {
    let value = message(locale, key);
    (!value.is_empty()).then_some(value)
}

pub(super) fn message(locale: Locale, key: &str) -> &'static str {
    let row = match key {
        "pinTooltip" => [
            "Pin to left sidebar",
            "固定到左侧栏",
            "左サイドバーに固定",
            "Fijar a la barra lateral izquierda",
            "Épingler sur la barre latérale gauche",
            "An die linke Seitenleiste anpinnen",
            "Закрепить на левой боковой панели",
            "Fixar na barra lateral esquerda",
        ],
        "pin" => [
            "Pin {name} to sidebar",
            "将{name}固定到侧边栏",
            "{name}をサイドバーに固定",
            "Fijar {name} en la barra lateral",
            "Épingler {name} à la barre latérale",
            "{name} an der Seitenleiste anheften",
            "Закрепить {name} на боковой панели",
            "Fixar {name} na barra lateral",
        ],
        "install" => [
            "Browse other plugins",
            "浏览更多插件",
            "他のプラグインを探す",
            "Explorar otros complementos",
            "Parcourir d'autres plugins",
            "Durchsuchen Sie andere Plugins",
            "Просмотрите другие плагины",
            "Procure outros plug-ins",
        ],
        "create" => [
            "Create your plugin",
            "创建你的插件",
            "プラグインを作成",
            "Crea tu complemento",
            "Créez votre plugin",
            "Erstellen Sie Ihr Plugin",
            "Создайте свой плагин",
            "Crie seu plug-in",
        ],
        "createPrompt.sidebar" => [
            "Create a DSH plugin with a left sidebar entry.",
            "创建一个带左侧栏入口的 DSH 插件。",
            "左サイドバーにエントリを持つ DSH プラグインを作成します。",
            "Cree un complemento DSH con una entrada en la barra lateral izquierda.",
            "Créez un plugin DSH avec une entrée dans la barre latérale gauche.",
            "Erstellen Sie ein DSH-Plugin mit einem Eintrag in der linken Seitenleiste.",
            "Создайте плагин DSH с записью на левой боковой панели.",
            "Crie um plug-in DSH com uma entrada na barra lateral esquerda.",
        ],
        "createPrompt.conversation" => [
            "Create a DSH conversation view plugin.",
            "创建一个 DSH 会话视图插件。",
            "DSH 会話ビュープラグインを作成します。",
            "Cree un complemento de vista de conversación DSH.",
            "Créez un plugin d'affichage de conversation DSH.",
            "Erstellen Sie ein DSH-Plugin für die Konversationsansicht.",
            "Создайте плагин просмотра диалога DSH.",
            "Crie um plug-in de visualização de conversa DSH.",
        ],
        "createPrompt.rightbar" => [
            "Create a DSH plugin with a right sidebar entry.",
            "创建一个带右侧栏入口的 DSH 插件。",
            "右サイドバーにエントリを持つ DSH プラグインを作成します。",
            "Cree un complemento DSH con una entrada en la barra lateral derecha.",
            "Créez un plugin DSH avec une entrée dans la barre latérale droite.",
            "Erstellen Sie ein DSH-Plugin mit einem Eintrag in der rechten Seitenleiste.",
            "Создайте плагин DSH с записью на правой боковой панели.",
            "Crie um plug-in DSH com uma entrada na barra lateral direita.",
        ],
        _ => return "",
    };
    row[locale as usize]
}
