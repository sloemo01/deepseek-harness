use dsh_ui_prelude::Locale;

/// Locale keys shared by every action-card dictionary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ActionCardKey {
    ExpandBrief,
    CollapseBrief,
    Dismiss,
    Dismissed,
    Unavailable,
    Transport,
    SettingsTitle,
    SettingsDescription,
    SettingsDetails,
    SettingsDetailsLabel,
    SettingsError,
}

impl ActionCardKey {
    pub const ALL: [Self; 11] = [
        Self::ExpandBrief,
        Self::CollapseBrief,
        Self::Dismiss,
        Self::Dismissed,
        Self::Unavailable,
        Self::Transport,
        Self::SettingsTitle,
        Self::SettingsDescription,
        Self::SettingsDetails,
        Self::SettingsDetailsLabel,
        Self::SettingsError,
    ];

    pub fn wire(self) -> &'static str {
        match self {
            Self::ExpandBrief => "expandBrief",
            Self::CollapseBrief => "collapseBrief",
            Self::Dismiss => "dismiss",
            Self::Dismissed => "dismissed",
            Self::Unavailable => "unavailable",
            Self::Transport => "transport",
            Self::SettingsTitle => "settings.title",
            Self::SettingsDescription => "settings.description",
            Self::SettingsDetails => "settings.details",
            Self::SettingsDetailsLabel => "settings.detailsLabel",
            Self::SettingsError => "settings.error",
        }
    }
}

/// Exact dictionary lookup used by the native locale-registry adapter.
pub fn lookup(locale: Locale, key: &str) -> Option<&'static str> {
    let row = match key {
        "expandBrief" => [
            "Show more",
            "展开",
            "すべて表示",
            "Mostrar más",
            "Afficher plus",
            "Mehr anzeigen",
            "Показать больше",
            "Mostrar mais",
        ],
        "collapseBrief" => [
            "Show less",
            "收起",
            "折りたたむ",
            "Mostrar menos",
            "Afficher moins",
            "Weniger anzeigen",
            "Показать меньше",
            "Mostrar menos",
        ],
        "dismiss" => [
            "Not now",
            "暂不需要",
            "今はしない",
            "Ahora no",
            "Pas maintenant",
            "Nicht jetzt",
            "Не сейчас",
            "Agora não",
        ],
        "dismissed" => [
            "Dismissed",
            "已忽略",
            "却下済み",
            "Descartado",
            "Ignoré",
            "Verworfen",
            "Отклонено",
            "Dispensado",
        ],
        "unavailable" => [
            "This action is unavailable. Check the plugin in Plugins.",
            "暂时无法执行，请到插件页面查看",
            "この操作は利用できません。プラグイン画面でプラグインを確認してください。",
            "Esta acción no está disponible. Revisa el complemento en Complementos.",
            "Cette action n'est pas disponible. Vérifiez le plugin dans Plugins.",
            "Diese Aktion ist nicht verfügbar. Prüfen Sie das Plugin unter Plugins.",
            "Это действие недоступно. Проверьте плагин в разделе «Плагины».",
            "Esta ação não está disponível. Verifique o plug-in em Plug-ins.",
        ],
        "transport" => [
            "Could not confirm the result. Reconnect and check the card before retrying.",
            "暂时无法确认结果，请重新连接并查看卡片状态后再重试",
            "結果を確認できませんでした。再接続してカードを確認してから再試行してください。",
            "No se pudo confirmar el resultado. Vuelve a conectarte y revisa la tarjeta antes de reintentar.",
            "Impossible de confirmer le résultat. Reconnectez-vous et vérifiez la carte avant de réessayer.",
            "Das Ergebnis konnte nicht bestätigt werden. Verbinden Sie sich erneut und prüfen Sie die Karte, bevor Sie es erneut versuchen.",
            "Не удалось подтвердить результат. Переподключитесь и проверьте карточку перед повторной попыткой.",
            "Não foi possível confirmar o resultado. Reconecte-se e verifique o cartão antes de tentar novamente.",
        ],
        "settings.title" => [
            "Personalized recommendations",
            "个性化推荐",
            "パーソナライズされたおすすめ",
            "Recomendaciones personalizadas",
            "Recommandations personnalisées",
            "Personalisierte Empfehlungen",
            "Персональные рекомендации",
            "Recomendações personalizadas",
        ],
        "settings.description" => [
            "Shows recommendation cards below the answer for what you want from DSH",
            "针对你对 DSH 的个性化需求，在回答下方展示推荐卡片",
            "DSH に対するあなた個人のニーズに合わせて、回答の下におすすめカードを表示します",
            "Muestra tarjetas de recomendación debajo de la respuesta para tus necesidades personalizadas en DSH",
            "Affiche des cartes de recommandation sous la réponse pour vos besoins personnalisés dans DSH",
            "Zeigt für Ihre individuellen Anforderungen an DSH Empfehlungskarten unter der Antwort an",
            "Показывает карточки рекомендаций под ответом с учетом ваших индивидуальных потребностей в DSH",
            "Mostra cartões de recomendação abaixo da resposta para suas necessidades personalizadas no DSH",
        ],
        "settings.details" => [
            "When you want a page or small tool you can keep, it proposes a new personalized page, built in the background after you click Create; when you ask how to do something in this app or say a capability is missing, it recommends the built-in plugin that provides it, turned on when you click Enable.",
            "想要能长期使用的页面或小工具时，提议新增个性化页面，点击创建后在后台生成；问到本应用怎么做某件事或缺少某项能力时，推荐对应的内置插件，点击启用后开启。",
            "長く使えるページや小さなツールが欲しいときは新しいパーソナルページを提案し、「作成」をクリックするとバックグラウンドで生成します。このアプリで何かをする方法を尋ねたときや機能が足りないと言ったときは、それを提供する内蔵プラグインを推薦し、「有効にする」をクリックすると有効になります。",
            "Cuando quieres una página o una pequeña herramienta para conservar, propone una nueva página personalizada, que se genera en segundo plano al hacer clic en Crear; cuando preguntas cómo hacer algo en esta aplicación o dices que falta una función, recomienda el complemento integrado que la ofrece, que se activa al hacer clic en Habilitar.",
            "Lorsque vous voulez une page ou un petit outil à conserver, propose une nouvelle page personnalisée, générée en arrière-plan après un clic sur Créer ; lorsque vous demandez comment faire quelque chose dans cette application ou signalez qu’une fonctionnalité manque, recommande le plugin intégré qui la fournit, activé lorsque vous cliquez sur Activer.",
            "Wenn Sie eine Seite oder ein kleines Tool zur dauerhaften Nutzung möchten, wird eine neue personalisierte Seite vorgeschlagen, die nach einem Klick auf Erstellen im Hintergrund erstellt wird; wenn Sie fragen, wie etwas in dieser App geht, oder sagen, dass eine Funktion fehlt, wird das integrierte Plugin empfohlen, das sie bereitstellt, und nach einem Klick auf Aktivieren eingeschaltet.",
            "Когда вам нужна страница или небольшой инструмент для постоянного использования, предлагает новую персональную страницу, которая создается в фоне после нажатия «Создать»; когда вы спрашиваете, как что-то сделать в этом приложении, или говорите, что не хватает какой-то возможности, рекомендует встроенный плагин, который ее предоставляет, и включает его после нажатия «Включить».",
            "Quando você quer uma página ou uma pequena ferramenta para manter, propõe uma nova página personalizada, gerada em segundo plano depois que você clica em Criar; quando você pergunta como fazer algo neste aplicativo ou diz que falta um recurso, recomenda o plug-in integrado que o oferece, ativado quando você clica em Ativar.",
        ],
        "settings.detailsLabel" => [
            "About personalized recommendations",
            "个性化推荐说明",
            "パーソナライズされたおすすめについて",
            "Acerca de las recomendaciones personalizadas",
            "À propos des recommandations personnalisées",
            "Über personalisierte Empfehlungen",
            "О персональных рекомендациях",
            "Sobre as recomendações personalizadas",
        ],
        "settings.error" => [
            "Could not save. Please try again.",
            "保存失败，请重试",
            "保存できませんでした。再試行してください。",
            "No se pudo guardar. Por favor inténtalo de nuevo.",
            "Impossible d'enregistrer. Veuillez réessayer.",
            "Konnte nicht gespeichert werden. Bitte versuchen Sie es erneut.",
            "Не удалось сохранить. Пожалуйста, попробуйте еще раз.",
            "Não foi possível salvar. Por favor, tente novamente.",
        ],
        _ => return None,
    };
    Some(row[locale as usize])
}

pub(super) fn message(locale: Locale, key: &str) -> &'static str {
    lookup(locale, key).unwrap_or("")
}

/// Iterate one complete locale dictionary in declaration order for a locale-registry adapter.
pub fn entries(locale: Locale) -> impl Iterator<Item = (&'static str, &'static str)> {
    ActionCardKey::ALL
        .into_iter()
        .filter_map(move |key| lookup(locale, key.wire()).map(|copy| (key.wire(), copy)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_has_copy_in_every_locale() {
        for key in ActionCardKey::ALL {
            for locale in Locale::ALL {
                assert!(
                    lookup(locale, key.wire()).is_some_and(|copy| !copy.is_empty()),
                    "missing {} for {}",
                    key.wire(),
                    locale.code()
                );
            }
        }
        assert_eq!(entries(Locale::En).count(), ActionCardKey::ALL.len());
        assert_eq!(lookup(Locale::En, "dismiss"), Some("Not now"));
        assert_eq!(
            lookup(Locale::Zh, "settings.error"),
            Some("保存失败，请重试")
        );
        assert_eq!(lookup(Locale::En, "unknown"), None);
    }
}
