use dsh_ui_prelude::Locale;

pub fn message(locale: Locale, key: &str) -> &'static str {
    let index = Locale::ALL
        .iter()
        .position(|&item| item == locale)
        .unwrap_or_default();
    let row = match key {
        "chip.label" => [
            "Plan",
            "计划",
            "計画",
            "Planificar",
            "Planifier",
            "Planen",
            "План",
            "Plano",
        ],
        "preview.title" => [
            "Plan",
            "计划",
            "計画",
            "Planificar",
            "Planifier",
            "Planen",
            "План",
            "Plano",
        ],
        "preview.document" => [
            "Plan · Markdown",
            "计划 · Markdown",
            "計画 · Markdown",
            "Plano · Markdown",
            "Plan · Markdown",
            "Plan · Markdown",
            "План · Markdown",
            "Plano · Markdown",
        ],
        "preview.action" => [
            "Open",
            "打开",
            "開く",
            "Abrir",
            "Ouvrir",
            "Öffnen",
            "Открыть",
            "Abrir",
        ],
        "preview.open" => [
            "Open plan in sidebar",
            "在侧边栏打开计划",
            "サイドバーで計画を開く",
            "Plan abierto en la barra lateral",
            "Plan ouvert dans la barre latérale",
            "Plan in der Seitenleiste öffnen",
            "Открытая планировка в боковой панели",
            "Abrir plano na barra lateral",
        ],
        "preview.full" => [
            "View full plan",
            "查看全文",
            "計画全体を表示",
            "Ver plano completo",
            "Voir le forfait complet",
            "Vollständigen Plan anzeigen",
            "Посмотреть полный план",
            "Ver plano completo",
        ],
        "preview.openNamed" => [
            "Open plan: {title}",
            "打开计划：{title}",
            "計画を開く: {title}",
            "Plan abierto: {title}",
            "Plan ouvert : {title}",
            "Offener Grundriss: {title}",
            "Открытая планировка: {title}",
            "Plano aberto: {title}",
        ],
        "preview.loading" => [
            "Loading plan…",
            "正在读取计划…",
            "計画を読み込み中…",
            "Cargando plan…",
            "Plan de chargement…",
            "Ladeplan…",
            "План загрузки…",
            "Carregando plano…",
        ],
        "preview.failed" => [
            "Could not load plan",
            "无法读取计划",
            "計画を読み込めませんでした",
            "No se pudo cargar el plan",
            "Impossible de charger le plan",
            "Plan konnte nicht geladen werden",
            "Не удалось загрузить план",
            "Não foi possível carregar o plano",
        ],
        "preview.invalidAddress" => [
            "Invalid plan address",
            "计划地址无效",
            "計画のアドレスが無効です",
            "Dirección del plan no válida",
            "Adresse du forfait invalide",
            "Ungültige Planadresse",
            "Неверный адрес плана",
            "Endereço do plano inválido",
        ],
        "preview.notFound" => [
            "This plan was not found",
            "未找到这份计划",
            "この計画は見つかりませんでした",
            "Este plan no fue encontrado.",
            "Ce plan n'a pas été trouvé",
            "Dieser Plan wurde nicht gefunden",
            "Этот план не найден",
            "Este plano não foi encontrado",
        ],
        "preview.unavailable" => [
            "Plan preview is unavailable",
            "计划预览不可用",
            "計画のプレビューを利用できません",
            "La vista previa del plan no está disponible",
            "L'aperçu du plan n'est pas disponible",
            "Die Planvorschau ist nicht verfügbar",
            "Предварительный просмотр плана недоступен.",
            "A visualização do plano não está disponível",
        ],
        "preview.expired" => [
            "This temporary plan preview has expired. Reopen it from the pending review card.",
            "临时计划预览已失效，请从仍在等待审批的卡片重新打开。",
            "この一時的な計画プレビューは期限切れです。保留中のレビューカードから再度開いてください。",
            "Esta vista previa del plan temporal ha caducado. Vuelva a abrirlo desde la tarjeta de revisión pendiente.",
            "Cet aperçu du plan temporaire a expiré. Rouvrez-le à partir de la carte de révision en attente.",
            "Diese temporäre Planvorschau ist abgelaufen. Öffnen Sie es erneut über die ausstehende Überprüfungskarte.",
            "Срок действия этой временной предварительной версии плана истек. Откройте его снова из карточки ожидающего рассмотрения.",
            "Esta visualização temporária do plano expirou. Reabra-o no cartão de revisão pendente.",
        ],
        "chip.on.aria" => [
            "Plan mode on, press to turn off",
            "计划模式已开启，按下关闭",
            "計画モードはオンです。押すとオフになります",
            "Modo plan activado, presione para apagar",
            "Mode Plan activé, appuyez pour désactiver",
            "Planmodus ein, zum Ausschalten drücken",
            "Режим планирования включен. Нажмите, чтобы выключить.",
            "Modo de planejamento ativado, pressione para desligar",
        ],
        "chip.on.title" => [
            "Plan mode on — click to turn off (/plan off)",
            "计划模式已开启 — 点击关闭（/plan off）",
            "計画モードはオンです — クリックでオフ (/plan off)",
            "Modo de planificación activado: haga clic para desactivar (/plan off)",
            "Mode Plan activé — cliquez pour désactiver (/plan off)",
            "Planmodus ein – zum Ausschalten klicken (/plan off)",
            "Режим планирования включен — нажмите, чтобы выключить (/plan off)",
            "Modo de planejamento ativado – clique para desligar (/plan off)",
        ],
        "chip.exitFailed" => [
            "Failed to exit plan mode",
            "退出计划模式失败",
            "計画モードを終了できませんでした",
            "No se pudo salir del modo de plan",
            "Échec de la sortie du mode Plan",
            "Der Planmodus konnte nicht beendet werden",
            "Не удалось выйти из режима планирования.",
            "Falha ao sair do modo de plano",
        ],
        _ => return "",
    };
    row[index]
}

/// Translate and substitute `{name}` placeholders in insertion order.
pub fn message_with(locale: Locale, key: &str, args: &[(&str, &str)]) -> String {
    let mut text = message(locale, key).to_owned();
    for (name, value) in args {
        text = text.replace(&format!("{{{name}}}"), value);
    }
    text
}
