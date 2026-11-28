//! Verbatim Cordis UI dictionaries for the eight shipped languages.
//!
//! Mirrors `packages/extensions/ui-cordis/src/client/locales.ts`: 51 keys per
//! language with identical key sets. English is the fallback for a missing key,
//! matching the Host locale service's merge semantics.

use std::collections::HashMap;
use std::sync::OnceLock;

/// Locale namespace the dictionaries register under.
pub const NS: &str = "cordis";

/// One shipped Cordis UI language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CordisLanguage {
    Zh,
    En,
    Ja,
    Es,
    Fr,
    De,
    Ru,
    Pt,
}

impl CordisLanguage {
    /// Every shipped language in registration order.
    pub const ALL: [CordisLanguage; 8] = [
        CordisLanguage::Zh,
        CordisLanguage::En,
        CordisLanguage::Ja,
        CordisLanguage::Es,
        CordisLanguage::Fr,
        CordisLanguage::De,
        CordisLanguage::Ru,
        CordisLanguage::Pt,
    ];

    /// BCP-47-style registration tag of this dictionary.
    pub fn tag(self) -> &'static str {
        match self {
            Self::Zh => "zh",
            Self::En => "en",
            Self::Ja => "ja",
            Self::Es => "es",
            Self::Fr => "fr",
            Self::De => "de",
            Self::Ru => "ru",
            Self::Pt => "pt",
        }
    }

    /// Resolve a language tag or locale name to its dictionary, defaulting to English.
    pub fn from_language(language: &str) -> Self {
        let lower = language.to_ascii_lowercase();
        for candidate in Self::ALL {
            if lower.starts_with(candidate.tag()) {
                return candidate;
            }
        }
        Self::En
    }

    /// The verbatim dictionary for this language.
    pub fn dictionary(self) -> &'static HashMap<&'static str, &'static str> {
        match self {
            Self::Zh => zh(),
            Self::En => en(),
            Self::Ja => ja(),
            Self::Es => es(),
            Self::Fr => fr(),
            Self::De => de(),
            Self::Ru => ru(),
            Self::Pt => pt(),
        }
    }

    /// Look up one key, falling back to English and then the empty string.
    pub fn t(self, key: &str) -> &'static str {
        if let Some(value) = self.dictionary().get(key) {
            return value;
        }
        en().get(key).copied().unwrap_or("")
    }

    /// Look up one key and substitute `{name}` placeholders in order.
    pub fn format(self, key: &str, replacements: &[(&str, &str)]) -> String {
        let mut text = self.t(key).to_owned();
        for (name, value) in replacements {
            text = text.replace(&format!("{{{name}}}"), value);
        }
        text
    }
}

fn zh() -> &'static HashMap<&'static str, &'static str> {
    static DICT: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    DICT.get_or_init(|| {
        [
            ("row.defineTitle", "注册 Cordis 插件"),
            ("a11y.preparing", "准备调用 Cordis 工具"),
            ("row.runTitle", "运行 Cordis 插件"),
            ("row.updateTitle", "更新 Cordis 插件"),
            ("row.stopTitle", "停止 Cordis 插件"),
            ("row.removeTitle", "移除 Cordis 插件"),
            ("purpose.missing", "(未填写用途)"),
            ("status.idle", "待激活"),
            ("status.awaitingApproval", "待审批"),
            ("status.failed", "运行失败"),
            ("status.clientPending", "Client 待激活"),
            ("status.running", "运行中"),
            ("status.removed", "已移除"),
            ("status.superseded", "已有更新"),
            ("run.removed", "包已不存在"),
            ("run.superseded", "已有更新的运行卡片，请查看下方"),
            ("panel.hint", "运行控制在左下角设置上方的 Cordis 面板"),
            ("panel.plugins.aria", "Cordis 插件"),
            ("panel.approvals.aria", "Cordis 审批"),
            ("panel.trigger", "Cordis Plugin"),
            ("panel.runningCount", "{count} running"),
            ("panel.title", "Cordis 插件"),
            ("panel.empty", "还没有定义任何插件"),
            ("panel.loading", "读取中…"),
            ("panel.readFailed", "读取插件清单失败：{message}"),
            ("panel.group.current", "当前会话"),
            ("panel.group.others", "其他会话"),
            ("panel.version", "版本"),
            ("panel.current", "当前：{packageId}"),
            ("panel.next", "待切换：{packageId}"),
            ("action.approve", "允许"),
            ("action.approveOnce", "仅允许此版本"),
            ("action.approvePlugin", "允许此插件的后续版本"),
            ("action.decline", "拒绝"),
            ("action.run", "运行"),
            ("action.stop", "停止"),
            ("action.remove", "移除"),
            ("action.retry", "重试"),
            ("action.rollback", "回退"),
            ("action.inspect", "查看"),
            (
                "render.failedAbdicated",
                "{slot} 渲染失败，已恢复默认界面：",
            ),
            ("render.failedHeld", "{slot} 渲染失败："),
            ("a11y.defining", "正在定义插件"),
            ("a11y.failed", "定义失败"),
            ("a11y.stopped", "定义已中断"),
            ("body.source", "插件代码"),
            ("body.hostCode", "Host"),
            ("body.clientCode", "Client"),
            ("body.output", "结果"),
            ("body.copy", "复制"),
            ("body.copied", "已复制"),
        ]
        .into_iter()
        .collect()
    })
}

fn en() -> &'static HashMap<&'static str, &'static str> {
    static DICT: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    DICT.get_or_init(|| {
        [
            ("row.defineTitle", "Register Cordis Plugin"),
            ("a11y.preparing", "Preparing a Cordis tool call"),
            ("row.runTitle", "Run Cordis Plugin"),
            ("row.updateTitle", "Update Cordis Plugin"),
            ("row.stopTitle", "Stop Cordis Plugin"),
            ("row.removeTitle", "Remove Cordis Plugin"),
            ("purpose.missing", "(no purpose given)"),
            ("status.idle", "Ready"),
            ("status.awaitingApproval", "Awaiting approval"),
            ("status.failed", "Run failed"),
            ("status.clientPending", "Client ready to activate"),
            ("status.running", "Running"),
            ("status.removed", "Removed"),
            ("status.superseded", "Newer run available"),
            ("run.removed", "This package no longer exists"),
            ("run.superseded", "A newer run card is available below"),
            (
                "panel.hint",
                "Run controls live in the Cordis panel above Settings",
            ),
            ("panel.plugins.aria", "Cordis plugins"),
            ("panel.approvals.aria", "Cordis approvals"),
            ("panel.trigger", "Cordis Plugin"),
            ("panel.runningCount", "{count} running"),
            ("panel.title", "Cordis plugins"),
            ("panel.empty", "No plugins defined yet"),
            ("panel.loading", "Reading…"),
            (
                "panel.readFailed",
                "Reading the plugin inventory failed: {message}",
            ),
            ("panel.group.current", "This session"),
            ("panel.group.others", "Other sessions"),
            ("panel.version", "Version"),
            ("panel.current", "Current: {packageId}"),
            ("panel.next", "Next: {packageId}"),
            ("action.approve", "Allow"),
            ("action.approveOnce", "Allow this version only"),
            (
                "action.approvePlugin",
                "Allow future versions of this plugin",
            ),
            ("action.decline", "Decline"),
            ("action.run", "Run"),
            ("action.stop", "Stop"),
            ("action.remove", "Remove"),
            ("action.retry", "Retry"),
            ("action.rollback", "Roll back"),
            ("action.inspect", "Inspect"),
            (
                "render.failedAbdicated",
                "Rendering failed in {slot}; the default UI was restored:",
            ),
            ("render.failedHeld", "Rendering failed in {slot}:"),
            ("a11y.defining", "Defining the plugin"),
            ("a11y.failed", "Definition failed"),
            ("a11y.stopped", "Definition interrupted"),
            ("body.source", "Plugin source"),
            ("body.hostCode", "Host"),
            ("body.clientCode", "Client"),
            ("body.output", "Result"),
            ("body.copy", "Copy"),
            ("body.copied", "Copied"),
        ]
        .into_iter()
        .collect()
    })
}

fn ja() -> &'static HashMap<&'static str, &'static str> {
    static DICT: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    DICT.get_or_init(|| {
        [
            ("row.defineTitle", "Cordis プラグインを登録"),
            ("a11y.preparing", "Cordis ツール呼び出しを準備中"),
            ("row.runTitle", "Cordis プラグインを実行"),
            ("row.updateTitle", "Cordis プラグインを更新"),
            ("row.stopTitle", "Cordis プラグインを停止"),
            ("row.removeTitle", "Cordis プラグインを削除"),
            ("purpose.missing", "（目的未指定）"),
            ("status.idle", "準備完了"),
            ("status.awaitingApproval", "承認待ち"),
            ("status.failed", "実行失敗"),
            (
                "status.clientPending",
                "クライアントのアクティベート準備完了",
            ),
            ("status.running", "実行中"),
            ("status.removed", "削除済み"),
            ("status.superseded", "新しい実行が利用可能"),
            ("run.removed", "このパッケージはもう存在しません"),
            ("run.superseded", "新しい実行カードが下にあります"),
            (
                "panel.hint",
                "実行コントロールは設定の上の Cordis パネルにあります",
            ),
            ("panel.plugins.aria", "Cordis プラグイン"),
            ("panel.approvals.aria", "Cordis の承認"),
            ("panel.trigger", "Cordis プラグイン"),
            ("panel.runningCount", "{count} 件実行中"),
            ("panel.title", "Cordis プラグイン"),
            ("panel.empty", "プラグインがまだ定義されていません"),
            ("panel.loading", "読み込み中…"),
            (
                "panel.readFailed",
                "プラグイン一覧の読み込みに失敗しました: {message}",
            ),
            ("panel.group.current", "このセッション"),
            ("panel.group.others", "他のセッション"),
            ("panel.version", "バージョン"),
            ("panel.current", "現在: {packageId}"),
            ("panel.next", "次: {packageId}"),
            ("action.approve", "許可"),
            ("action.approveOnce", "このバージョンのみ許可"),
            (
                "action.approvePlugin",
                "このプラグインの今後のバージョンを許可",
            ),
            ("action.decline", "拒否"),
            ("action.run", "実行"),
            ("action.stop", "停止"),
            ("action.remove", "削除"),
            ("action.retry", "再試行"),
            ("action.rollback", "ロールバック"),
            ("action.inspect", "検査"),
            (
                "render.failedAbdicated",
                "{slot} でのレンダリングに失敗しました。デフォルト UI を復元しました:",
            ),
            (
                "render.failedHeld",
                "{slot} でのレンダリングに失敗しました:",
            ),
            ("a11y.defining", "プラグインを定義中"),
            ("a11y.failed", "定義に失敗しました"),
            ("a11y.stopped", "定義が中断されました"),
            ("body.source", "プラグインのソース"),
            ("body.hostCode", "ホスト"),
            ("body.clientCode", "クライアント"),
            ("body.output", "結果"),
            ("body.copy", "コピー"),
            ("body.copied", "コピーしました"),
        ]
        .into_iter()
        .collect()
    })
}

fn es() -> &'static HashMap<&'static str, &'static str> {
    static DICT: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    DICT.get_or_init(|| {
        [
        ("row.defineTitle", "Registrar el complemento Cordis"),
        ("a11y.preparing", "Preparando una llamada a la herramienta Cordis"),
        ("row.runTitle", "Ejecute el complemento Cordis"),
        ("row.updateTitle", "Actualizar el complemento Cordis"),
        ("row.stopTitle", "Detener el complemento Cordis"),
        ("row.removeTitle", "Eliminar el complemento Cordis"),
        ("purpose.missing", "(sin propósito dado)"),
        ("status.idle", "Listo"),
        ("status.awaitingApproval", "En espera de aprobación"),
        ("status.failed", "La ejecución falló"),
        ("status.clientPending", "Cliente listo para activar"),
        ("status.running", "corriendo"),
        ("status.removed", "Eliminado"),
        ("status.superseded", "Ejecución más nueva disponible"),
        ("run.removed", "Este paquete ya no existe"),
        ("run.superseded", "Una tarjeta de ejecución más nueva está disponible a continuación"),
        ("panel.hint", "Ejecute controles en vivo en el panel Cordis arriba de Configuración"),
        ("panel.plugins.aria", "Complementos Cordis"),
        ("panel.approvals.aria", "Aprobaciones Cordis"),
        ("panel.trigger", "Complemento Cordis"),
        ("panel.runningCount", "{count} corriendo"),
        ("panel.title", "Complementos Cordis"),
        ("panel.empty", "Aún no se han definido complementos"),
        ("panel.loading", "Leyendo…"),
        ("panel.readFailed", "Error al leer el inventario de complementos: {message}"),
        ("panel.group.current", "Esta sesión"),
        ("panel.group.others", "Otras sesiones"),
        ("panel.version", "Versión"),
        ("panel.current", "Actual: {packageId}"),
        ("panel.next", "Siguiente: {packageId}"),
        ("action.approve", "Permitir"),
        ("action.approveOnce", "Permitir solo esta versión"),
        ("action.approvePlugin", "Permitir versiones futuras de este complemento"),
        ("action.decline", "Rechazar"),
        ("action.run", "correr"),
        ("action.stop", "Detener"),
        ("action.remove", "Quitar"),
        ("action.retry", "Reintentar"),
        ("action.rollback", "retroceder"),
        ("action.inspect", "inspeccionar"),
        ("render.failedAbdicated", "Error de renderizado en {slot}; se restauró la interfaz de usuario predeterminada:"),
        ("render.failedHeld", "Error de renderizado en {slot}:"),
        ("a11y.defining", "Definiendo el complemento"),
        ("a11y.failed", "Definición fallida"),
        ("a11y.stopped", "Definición interrumpida"),
        ("body.source", "Fuente del complemento"),
        ("body.hostCode", "Anfitrión"),
        ("body.clientCode", "Cliente"),
        ("body.output", "Resultado"),
        ("body.copy", "Copiar"),
        ("body.copied", "Copiado"),
        ]
        .into_iter()
        .collect()
    })
}

fn fr() -> &'static HashMap<&'static str, &'static str> {
    static DICT: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    DICT.get_or_init(|| {
        [
        ("row.defineTitle", "Enregistrer le plugin Cordis"),
        ("a11y.preparing", "Préparation d'un appel d'outil Cordis"),
        ("row.runTitle", "Exécuter le plugin Cordis"),
        ("row.updateTitle", "Mettre à jour le plug-in Cordis"),
        ("row.stopTitle", "Arrêter le plug-in Cordis"),
        ("row.removeTitle", "Supprimer le plug-in Cordis"),
        ("purpose.missing", "(aucun but donné)"),
        ("status.idle", "Prêt"),
        ("status.awaitingApproval", "En attente d'approbation"),
        ("status.failed", "Échec de l'exécution"),
        ("status.clientPending", "Client prêt à activer"),
        ("status.running", "Courir"),
        ("status.removed", "Supprimé"),
        ("status.superseded", "Exécution plus récente disponible"),
        ("run.removed", "Ce forfait n'existe plus"),
        ("run.superseded", "Une carte de course plus récente est disponible ci-dessous"),
        ("panel.hint", "Exécutez les contrôles en direct dans le panneau Cordis au-dessus des paramètres"),
        ("panel.plugins.aria", "Plugins Cordis"),
        ("panel.approvals.aria", "Homologations Cordis"),
        ("panel.trigger", "Plugin Cordis"),
        ("panel.runningCount", "{count} en cours d'exécution"),
        ("panel.title", "Plugins Cordis"),
        ("panel.empty", "Aucun plugin défini pour l'instant"),
        ("panel.loading", "Lecture…"),
        ("panel.readFailed", "Échec de la lecture de l'inventaire du plugin : {message}"),
        ("panel.group.current", "Cette séance"),
        ("panel.group.others", "Autres séances"),
        ("panel.version", "Version"),
        ("panel.current", "Actuel : {packageId}"),
        ("panel.next", "Suivant : {packageId}"),
        ("action.approve", "Autoriser"),
        ("action.approveOnce", "Autoriser cette version uniquement"),
        ("action.approvePlugin", "Autoriser les futures versions de ce plugin"),
        ("action.decline", "Refuser"),
        ("action.run", "Courir"),
        ("action.stop", "Arrêter"),
        ("action.remove", "Supprimer"),
        ("action.retry", "Réessayer"),
        ("action.rollback", "Revenir en arrière"),
        ("action.inspect", "Inspecter"),
        ("render.failedAbdicated", "Le rendu a échoué dans {slot} ; l'interface utilisateur par défaut a été restaurée :"),
        ("render.failedHeld", "Échec du rendu dans {slot} :"),
        ("a11y.defining", "Définir le plugin"),
        ("a11y.failed", "Échec de la définition"),
        ("a11y.stopped", "Définition interrompue"),
        ("body.source", "Source du plugin"),
        ("body.hostCode", "Hôte"),
        ("body.clientCode", "Client"),
        ("body.output", "Résultat"),
        ("body.copy", "Copier"),
        ("body.copied", "Copié"),
        ]
        .into_iter()
        .collect()
    })
}

fn de() -> &'static HashMap<&'static str, &'static str> {
    static DICT: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    DICT.get_or_init(|| {
        [
        ("row.defineTitle", "Registrieren Sie das Cordis-Plugin"),
        ("a11y.preparing", "Vorbereiten eines Cordis-Toolaufrufs"),
        ("row.runTitle", "Führen Sie das Cordis-Plugin aus"),
        ("row.updateTitle", "Aktualisieren Sie das Cordis-Plugin"),
        ("row.stopTitle", "Stoppen Sie das Cordis-Plugin"),
        ("row.removeTitle", "Entfernen Sie das Cordis-Plugin"),
        ("purpose.missing", "(kein Zweck angegeben)"),
        ("status.idle", "Bereit"),
        ("status.awaitingApproval", "Warten auf Genehmigung"),
        ("status.failed", "Ausführung fehlgeschlagen"),
        ("status.clientPending", "Client bereit zur Aktivierung"),
        ("status.running", "Laufen"),
        ("status.removed", "Entfernt"),
        ("status.superseded", "Neuere Ausführung verfügbar"),
        ("run.removed", "Dieses Paket existiert nicht mehr"),
        ("run.superseded", "Eine neuere Laufkarte ist unten verfügbar"),
        ("panel.hint", "Führen Sie die Steuerelemente live im Cordis-Bedienfeld über den Einstellungen aus"),
        ("panel.plugins.aria", "Cordis-Plugins"),
        ("panel.approvals.aria", "Cordis-Zulassungen"),
        ("panel.trigger", "Cordis-Plugin"),
        ("panel.runningCount", "{count} läuft"),
        ("panel.title", "Cordis-Plugins"),
        ("panel.empty", "Noch keine Plugins definiert"),
        ("panel.loading", "Lesen…"),
        ("panel.readFailed", "Das Lesen des Plugin-Inventars ist fehlgeschlagen: {message}"),
        ("panel.group.current", "Diese Sitzung"),
        ("panel.group.others", "Andere Sitzungen"),
        ("panel.version", "Version"),
        ("panel.current", "Aktuell: {packageId}"),
        ("panel.next", "Weiter: {packageId}"),
        ("action.approve", "Erlauben"),
        ("action.approveOnce", "Nur diese Version zulassen"),
        ("action.approvePlugin", "Zukünftige Versionen dieses Plugins zulassen"),
        ("action.decline", "Ablehnen"),
        ("action.run", "Lauf"),
        ("action.stop", "Stopp"),
        ("action.remove", "Entfernen"),
        ("action.retry", "Erneut versuchen"),
        ("action.rollback", "Zurückrollen"),
        ("action.inspect", "Inspizieren"),
        ("render.failedAbdicated", "Das Rendern ist in {slot} fehlgeschlagen. Die Standard-Benutzeroberfläche wurde wiederhergestellt:"),
        ("render.failedHeld", "Das Rendern ist in {slot} fehlgeschlagen:"),
        ("a11y.defining", "Definieren des Plugins"),
        ("a11y.failed", "Definition fehlgeschlagen"),
        ("a11y.stopped", "Definition unterbrochen"),
        ("body.source", "Plugin-Quelle"),
        ("body.hostCode", "Gastgeber"),
        ("body.clientCode", "Kunde"),
        ("body.output", "Ergebnis"),
        ("body.copy", "Kopieren"),
        ("body.copied", "Kopiert"),
        ]
        .into_iter()
        .collect()
    })
}

fn ru() -> &'static HashMap<&'static str, &'static str> {
    static DICT: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    DICT.get_or_init(|| {
        [
        ("row.defineTitle", "Зарегистрировать плагин Cordis"),
        ("a11y.preparing", "Подготовка вызова инструмента Cordis"),
        ("row.runTitle", "Запустите плагин Cordis"),
        ("row.updateTitle", "Обновите плагин Cordis"),
        ("row.stopTitle", "Остановить плагин Cordis"),
        ("row.removeTitle", "Удалить плагин Cordis"),
        ("purpose.missing", "(цель не указана)"),
        ("status.idle", "Готово"),
        ("status.awaitingApproval", "Ожидает одобрения"),
        ("status.failed", "Запустить не удалось"),
        ("status.clientPending", "Клиент готов к активации"),
        ("status.running", "Бег"),
        ("status.removed", "Удален"),
        ("status.superseded", "Доступна новая версия"),
        ("run.removed", "Этот пакет больше не существует"),
        ("run.superseded", "Более новая карта запуска доступна ниже."),
        ("panel.hint", "Запускайте элементы управления в реальном времени на панели Cordis над настройками."),
        ("panel.plugins.aria", "Плагины Cordis"),
        ("panel.approvals.aria", "Допуски Cordis"),
        ("panel.trigger", "Плагин Cordis"),
        ("panel.runningCount", "{count} работает"),
        ("panel.title", "Плагины Cordis"),
        ("panel.empty", "Плагины еще не определены"),
        ("panel.loading", "Чтение…"),
        ("panel.readFailed", "Не удалось прочитать список плагинов: {message}."),
        ("panel.group.current", "Эта сессия"),
        ("panel.group.others", "Другие сессии"),
        ("panel.version", "Версия"),
        ("panel.current", "Текущий: {packageId}"),
        ("panel.next", "Далее: {packageId}"),
        ("action.approve", "Разрешить"),
        ("action.approveOnce", "Разрешить только эту версию"),
        ("action.approvePlugin", "Разрешить будущие версии этого плагина"),
        ("action.decline", "Снижение"),
        ("action.run", "Беги"),
        ("action.stop", "Стоп"),
        ("action.remove", "Удалить"),
        ("action.retry", "Повторить"),
        ("action.rollback", "Откат назад"),
        ("action.inspect", "Осмотреть"),
        ("render.failedAbdicated", "Не удалось выполнить рендеринг в {slot}; пользовательский интерфейс по умолчанию был восстановлен:"),
        ("render.failedHeld", "Не удалось выполнить рендеринг в {slot}:"),
        ("a11y.defining", "Определение плагина"),
        ("a11y.failed", "Определение не выполнено"),
        ("a11y.stopped", "Определение прервано"),
        ("body.source", "Источник плагина"),
        ("body.hostCode", "Хост"),
        ("body.clientCode", "Клиент"),
        ("body.output", "Результат"),
        ("body.copy", "Копировать"),
        ("body.copied", "Скопировано"),
        ]
        .into_iter()
        .collect()
    })
}

fn pt() -> &'static HashMap<&'static str, &'static str> {
    static DICT: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    DICT.get_or_init(|| {
        [
            ("row.defineTitle", "Registre o plug-in Cordis"),
            (
                "a11y.preparing",
                "Preparando uma chamada de ferramenta Cordis",
            ),
            ("row.runTitle", "Execute o plug-in Cordis"),
            ("row.updateTitle", "Atualizar plug-in Cordis"),
            ("row.stopTitle", "Parar o plug-in Cordis"),
            ("row.removeTitle", "Remover plug-in Cordis"),
            ("purpose.missing", "(sem propósito dado)"),
            ("status.idle", "Pronto"),
            ("status.awaitingApproval", "Aguardando aprovação"),
            ("status.failed", "Falha na execução"),
            ("status.clientPending", "Cliente pronto para ativar"),
            ("status.running", "Correndo"),
            ("status.removed", "Removido"),
            ("status.superseded", "Execução mais recente disponível"),
            ("run.removed", "Este pacote não existe mais"),
            (
                "run.superseded",
                "Um cartão de corrida mais recente está disponível abaixo",
            ),
            (
                "panel.hint",
                "Execute os controles ao vivo no painel Cordis acima de Configurações",
            ),
            ("panel.plugins.aria", "Cordis plug-ins"),
            ("panel.approvals.aria", "Cordis aprovações"),
            ("panel.trigger", "Cordis Plug-in"),
            ("panel.runningCount", "{count} em execução"),
            ("panel.title", "Cordis plug-ins"),
            ("panel.empty", "Nenhum plug-in definido ainda"),
            ("panel.loading", "Lendo…"),
            (
                "panel.readFailed",
                "Falha na leitura do inventário do plug-in: {message}",
            ),
            ("panel.group.current", "Esta sessão"),
            ("panel.group.others", "Outras sessões"),
            ("panel.version", "Versão"),
            ("panel.current", "Atual: {packageId}"),
            ("panel.next", "Próximo: {packageId}"),
            ("action.approve", "Permitir"),
            ("action.approveOnce", "Permitir apenas esta versão"),
            (
                "action.approvePlugin",
                "Permitir versões futuras deste plugin",
            ),
            ("action.decline", "Recusar"),
            ("action.run", "Corre"),
            ("action.stop", "Pare"),
            ("action.remove", "Remover"),
            ("action.retry", "Tentar novamente"),
            ("action.rollback", "Reverter"),
            ("action.inspect", "Inspecionar"),
            (
                "render.failedAbdicated",
                "A renderização falhou em {slot}; a IU padrão foi restaurada:",
            ),
            ("render.failedHeld", "Falha na renderização em {slot}:"),
            ("a11y.defining", "Definindo o plug-in"),
            ("a11y.failed", "Falha na definição"),
            ("a11y.stopped", "Definição interrompida"),
            ("body.source", "Fonte do plug-in"),
            ("body.hostCode", "Anfitrião"),
            ("body.clientCode", "Cliente"),
            ("body.output", "Resultado"),
            ("body.copy", "Copiar"),
            ("body.copied", "Copiado"),
        ]
        .into_iter()
        .collect()
    })
}

/// All translation keys of the canonical `zh` key set, sorted.
pub fn cordis_keys() -> Vec<&'static str> {
    let mut keys: Vec<&'static str> = zh().keys().copied().collect();
    keys.sort_unstable();
    keys
}
