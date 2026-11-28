//! Exact `deepseekChatImport` locale dictionaries and formatting helpers.

/// Dictionary namespace owned by this plugin.
pub const NS: &str = "deepseekChatImport";

/// One complete dictionary row: language, key, message.
pub const MESSAGES: &[(&str, &str, &str)] = &[
    ("zh", "action.label", "导入 DeepSeek 会话"),
    ("zh", "dialog.title", "导入 DeepSeek 会话记录"),
    (
        "zh",
        "dialog.description",
        "选择从 DeepSeek 官网导出的 ZIP 文件（deepseek_data-*.zip），以及接收这些会话的工作区。",
    ),
    ("zh", "dialog.file", "导出文件"),
    ("zh", "dialog.chooseFile", "选择文件…"),
    ("zh", "dialog.changeFile", "重新选择"),
    ("zh", "dialog.workspace", "工作区"),
    ("zh", "dialog.chooseWorkspace", "选择工作区"),
    ("zh", "dialog.cancel", "取消"),
    ("zh", "dialog.close", "关闭"),
    ("zh", "dialog.import", "导入"),
    ("zh", "dialog.importing", "正在导入…"),
    ("zh", "dialog.importingCount", "正在导入 {done}/{total}"),
    ("zh", "dialog.uploading", "正在上传 {percent}%"),
    ("zh", "dialog.done", "完成"),
    (
        "zh",
        "result.imported.one",
        "已导入 {count} 个会话到工作区 {name}。",
    ),
    (
        "zh",
        "result.imported.other",
        "已导入 {count} 个会话到工作区 {name}。",
    ),
    (
        "zh",
        "result.omitted.one",
        "{count} 个较早的会话超出导入上限，未导入。",
    ),
    (
        "zh",
        "result.omitted.other",
        "{count} 个较早的会话超出导入上限，未导入。",
    ),
    ("zh", "result.skipped.one", "{count} 个会话无法导入。"),
    ("zh", "result.skipped.other", "{count} 个会话无法导入。"),
    (
        "zh",
        "error.missing-manifest",
        "这不是 DeepSeek 导出数据：缺少 manifest.json。",
    ),
    (
        "zh",
        "error.missing-index",
        "这不是 DeepSeek 导出数据：缺少 chat_session_index.json，或该文件无法读取。",
    ),
    ("zh", "error.unsupported-version", "不支持该导出格式版本。"),
    (
        "zh",
        "error.unreadable-archive",
        "该文件不是可读取的 ZIP 压缩包。",
    ),
    (
        "zh",
        "error.no-conversations",
        "导出数据中没有可导入的会话。",
    ),
    ("zh", "error.too-large", "文件过大：最多 {limit}。"),
    (
        "zh",
        "error.workspace-not-found",
        "所选工作区已不存在，请重新选择。",
    ),
    ("zh", "error.busy", "已有一个导入正在进行，请稍后再试。"),
    ("zh", "error.upload-failed", "上传失败：{message}"),
    ("zh", "error.unknown", "导入失败：{message}"),
    ("en", "action.label", "Import DeepSeek chats"),
    ("en", "dialog.title", "Import DeepSeek chat history"),
    (
        "en",
        "dialog.description",
        "Choose the ZIP file exported from the DeepSeek website (deepseek_data-*.zip) and the workspace that receives the sessions.",
    ),
    ("en", "dialog.file", "Export file"),
    ("en", "dialog.chooseFile", "Choose file…"),
    ("en", "dialog.changeFile", "Change"),
    ("en", "dialog.workspace", "Workspace"),
    ("en", "dialog.chooseWorkspace", "Choose workspace"),
    ("en", "dialog.cancel", "Cancel"),
    ("en", "dialog.close", "Close"),
    ("en", "dialog.import", "Import"),
    ("en", "dialog.importing", "Importing…"),
    ("en", "dialog.importingCount", "Importing {done}/{total}"),
    ("en", "dialog.uploading", "Uploading {percent}%"),
    ("en", "dialog.done", "Done"),
    (
        "en",
        "result.imported.one",
        "Imported {count} session into the {name} workspace.",
    ),
    (
        "en",
        "result.imported.other",
        "Imported {count} sessions into the {name} workspace.",
    ),
    (
        "en",
        "result.omitted.one",
        "{count} older conversation exceeded the import limit and was not imported.",
    ),
    (
        "en",
        "result.omitted.other",
        "{count} older conversations exceeded the import limit and were not imported.",
    ),
    (
        "en",
        "result.skipped.one",
        "{count} conversation could not be imported.",
    ),
    (
        "en",
        "result.skipped.other",
        "{count} conversations could not be imported.",
    ),
    (
        "en",
        "error.missing-manifest",
        "This is not a DeepSeek export: manifest.json is missing.",
    ),
    (
        "en",
        "error.missing-index",
        "This is not a DeepSeek export: chat_session_index.json is missing or unreadable.",
    ),
    (
        "en",
        "error.unsupported-version",
        "This export format version is not supported.",
    ),
    (
        "en",
        "error.unreadable-archive",
        "The file is not a readable ZIP archive.",
    ),
    (
        "en",
        "error.no-conversations",
        "The export contains no conversations that can be imported.",
    ),
    (
        "en",
        "error.too-large",
        "The file is too large: the limit is {limit}.",
    ),
    (
        "en",
        "error.workspace-not-found",
        "The chosen workspace no longer exists. Choose another one.",
    ),
    (
        "en",
        "error.busy",
        "Another import is running. Try again later.",
    ),
    ("en", "error.upload-failed", "Upload failed: {message}"),
    ("en", "error.unknown", "Import failed: {message}"),
    ("ja", "action.label", "DeepSeek のチャットをインポート"),
    ("ja", "dialog.title", "DeepSeek のチャット履歴をインポート"),
    (
        "ja",
        "dialog.description",
        "DeepSeek の Web サイトからエクスポートした ZIP ファイル（deepseek_data-*.zip）と、セッションを受け取るワークスペースを選択してください。",
    ),
    ("ja", "dialog.file", "エクスポートファイル"),
    ("ja", "dialog.chooseFile", "ファイルを選択…"),
    ("ja", "dialog.changeFile", "変更"),
    ("ja", "dialog.workspace", "ワークスペース"),
    ("ja", "dialog.chooseWorkspace", "ワークスペースを選択"),
    ("ja", "dialog.cancel", "キャンセル"),
    ("ja", "dialog.close", "閉じる"),
    ("ja", "dialog.import", "インポート"),
    ("ja", "dialog.importing", "インポート中…"),
    ("ja", "dialog.importingCount", "インポート中 {done}/{total}"),
    ("ja", "dialog.uploading", "アップロード中 {percent}%"),
    ("ja", "dialog.done", "完了"),
    (
        "ja",
        "result.imported.one",
        "{count} 件のセッションをワークスペース {name} にインポートしました。",
    ),
    (
        "ja",
        "result.imported.other",
        "{count} 件のセッションをワークスペース {name} にインポートしました。",
    ),
    (
        "ja",
        "result.omitted.one",
        "古い {count} 件の会話はインポート上限を超えたため、インポートされませんでした。",
    ),
    (
        "ja",
        "result.omitted.other",
        "古い {count} 件の会話はインポート上限を超えたため、インポートされませんでした。",
    ),
    (
        "ja",
        "result.skipped.one",
        "{count} 件の会話をインポートできませんでした。",
    ),
    (
        "ja",
        "result.skipped.other",
        "{count} 件の会話をインポートできませんでした。",
    ),
    (
        "ja",
        "error.missing-manifest",
        "DeepSeek のエクスポートではありません: manifest.json がありません。",
    ),
    (
        "ja",
        "error.missing-index",
        "DeepSeek のエクスポートではありません: chat_session_index.json がないか、読み取れません。",
    ),
    (
        "ja",
        "error.unsupported-version",
        "このエクスポート形式のバージョンには対応していません。",
    ),
    (
        "ja",
        "error.unreadable-archive",
        "このファイルは読み取り可能な ZIP アーカイブではありません。",
    ),
    (
        "ja",
        "error.no-conversations",
        "エクスポートにインポートできる会話がありません。",
    ),
    (
        "ja",
        "error.too-large",
        "ファイルが大きすぎます。上限は {limit} です。",
    ),
    (
        "ja",
        "error.workspace-not-found",
        "選択したワークスペースはもう存在しません。別のワークスペースを選択してください。",
    ),
    (
        "ja",
        "error.busy",
        "別のインポートが実行中です。しばらくしてからやり直してください。",
    ),
    (
        "ja",
        "error.upload-failed",
        "アップロードに失敗しました: {message}",
    ),
    ("ja", "error.unknown", "インポートに失敗しました: {message}"),
    ("es", "action.label", "Importar chats de DeepSeek"),
    (
        "es",
        "dialog.title",
        "Importar el historial de chats de DeepSeek",
    ),
    (
        "es",
        "dialog.description",
        "Elige el archivo ZIP exportado desde el sitio web de DeepSeek (deepseek_data-*.zip) y el espacio de trabajo que recibirá las sesiones.",
    ),
    ("es", "dialog.file", "Archivo exportado"),
    ("es", "dialog.chooseFile", "Elegir archivo…"),
    ("es", "dialog.changeFile", "Cambiar"),
    ("es", "dialog.workspace", "Espacio de trabajo"),
    ("es", "dialog.chooseWorkspace", "Elegir espacio de trabajo"),
    ("es", "dialog.cancel", "Cancelar"),
    ("es", "dialog.close", "Cerrar"),
    ("es", "dialog.import", "Importar"),
    ("es", "dialog.importing", "Importando…"),
    ("es", "dialog.importingCount", "Importando {done}/{total}"),
    ("es", "dialog.uploading", "Subiendo {percent}%"),
    ("es", "dialog.done", "Listo"),
    (
        "es",
        "result.imported.one",
        "Se importó {count} sesión en el espacio de trabajo {name}.",
    ),
    (
        "es",
        "result.imported.other",
        "Se importaron {count} sesiones en el espacio de trabajo {name}.",
    ),
    (
        "es",
        "result.omitted.one",
        "{count} conversación más antigua superó el límite de importación y no se importó.",
    ),
    (
        "es",
        "result.omitted.other",
        "{count} conversaciones más antiguas superaron el límite de importación y no se importaron.",
    ),
    (
        "es",
        "result.skipped.one",
        "No se pudo importar {count} conversación.",
    ),
    (
        "es",
        "result.skipped.other",
        "No se pudieron importar {count} conversaciones.",
    ),
    (
        "es",
        "error.missing-manifest",
        "No es una exportación de DeepSeek: falta manifest.json.",
    ),
    (
        "es",
        "error.missing-index",
        "No es una exportación de DeepSeek: falta chat_session_index.json o no se puede leer.",
    ),
    (
        "es",
        "error.unsupported-version",
        "Esta versión del formato de exportación no es compatible.",
    ),
    (
        "es",
        "error.unreadable-archive",
        "El archivo no es un ZIP legible.",
    ),
    (
        "es",
        "error.no-conversations",
        "La exportación no contiene conversaciones que se puedan importar.",
    ),
    (
        "es",
        "error.too-large",
        "El archivo es demasiado grande: el límite es {limit}.",
    ),
    (
        "es",
        "error.workspace-not-found",
        "El espacio de trabajo elegido ya no existe. Elige otro.",
    ),
    (
        "es",
        "error.busy",
        "Ya hay una importación en curso. Inténtalo más tarde.",
    ),
    ("es", "error.upload-failed", "Error al subir: {message}"),
    ("es", "error.unknown", "Error al importar: {message}"),
    ("fr", "action.label", "Importer des discussions DeepSeek"),
    (
        "fr",
        "dialog.title",
        "Importer l’historique des discussions DeepSeek",
    ),
    (
        "fr",
        "dialog.description",
        "Choisissez le fichier ZIP exporté depuis le site DeepSeek (deepseek_data-*.zip) et l’espace de travail qui recevra les sessions.",
    ),
    ("fr", "dialog.file", "Fichier exporté"),
    ("fr", "dialog.chooseFile", "Choisir un fichier…"),
    ("fr", "dialog.changeFile", "Changer"),
    ("fr", "dialog.workspace", "Espace de travail"),
    (
        "fr",
        "dialog.chooseWorkspace",
        "Choisir un espace de travail",
    ),
    ("fr", "dialog.cancel", "Annuler"),
    ("fr", "dialog.close", "Fermer"),
    ("fr", "dialog.import", "Importer"),
    ("fr", "dialog.importing", "Importation…"),
    ("fr", "dialog.importingCount", "Importation {done}/{total}"),
    ("fr", "dialog.uploading", "Envoi {percent} %"),
    ("fr", "dialog.done", "Terminé"),
    (
        "fr",
        "result.imported.one",
        "{count} session importée dans l’espace de travail {name}.",
    ),
    (
        "fr",
        "result.imported.other",
        "{count} sessions importées dans l’espace de travail {name}.",
    ),
    (
        "fr",
        "result.omitted.one",
        "{count} conversation plus ancienne dépassait la limite d’importation et n’a pas été importée.",
    ),
    (
        "fr",
        "result.omitted.other",
        "{count} conversations plus anciennes dépassaient la limite d’importation et n’ont pas été importées.",
    ),
    (
        "fr",
        "result.skipped.one",
        "{count} conversation n’a pas pu être importée.",
    ),
    (
        "fr",
        "result.skipped.other",
        "{count} conversations n’ont pas pu être importées.",
    ),
    (
        "fr",
        "error.missing-manifest",
        "Ce n’est pas un export DeepSeek : manifest.json est absent.",
    ),
    (
        "fr",
        "error.missing-index",
        "Ce n’est pas un export DeepSeek : chat_session_index.json est absent ou illisible.",
    ),
    (
        "fr",
        "error.unsupported-version",
        "Cette version du format d’export n’est pas prise en charge.",
    ),
    (
        "fr",
        "error.unreadable-archive",
        "Le fichier n’est pas une archive ZIP lisible.",
    ),
    (
        "fr",
        "error.no-conversations",
        "L’export ne contient aucune conversation importable.",
    ),
    (
        "fr",
        "error.too-large",
        "Le fichier est trop volumineux : la limite est de {limit}.",
    ),
    (
        "fr",
        "error.workspace-not-found",
        "L’espace de travail choisi n’existe plus. Choisissez-en un autre.",
    ),
    (
        "fr",
        "error.busy",
        "Une autre importation est en cours. Réessayez plus tard.",
    ),
    ("fr", "error.upload-failed", "Échec de l’envoi : {message}"),
    ("fr", "error.unknown", "Échec de l’importation : {message}"),
    ("de", "action.label", "DeepSeek-Chats importieren"),
    ("de", "dialog.title", "DeepSeek-Chatverlauf importieren"),
    (
        "de",
        "dialog.description",
        "Wähle die von der DeepSeek-Website exportierte ZIP-Datei (deepseek_data-*.zip) und den Arbeitsbereich, der die Sitzungen erhält.",
    ),
    ("de", "dialog.file", "Exportdatei"),
    ("de", "dialog.chooseFile", "Datei auswählen…"),
    ("de", "dialog.changeFile", "Ändern"),
    ("de", "dialog.workspace", "Arbeitsbereich"),
    ("de", "dialog.chooseWorkspace", "Arbeitsbereich auswählen"),
    ("de", "dialog.cancel", "Abbrechen"),
    ("de", "dialog.close", "Schließen"),
    ("de", "dialog.import", "Importieren"),
    ("de", "dialog.importing", "Wird importiert…"),
    (
        "de",
        "dialog.importingCount",
        "Wird importiert {done}/{total}",
    ),
    ("de", "dialog.uploading", "Wird hochgeladen {percent} %"),
    ("de", "dialog.done", "Fertig"),
    (
        "de",
        "result.imported.one",
        "{count} Sitzung in den Arbeitsbereich {name} importiert.",
    ),
    (
        "de",
        "result.imported.other",
        "{count} Sitzungen in den Arbeitsbereich {name} importiert.",
    ),
    (
        "de",
        "result.omitted.one",
        "{count} ältere Unterhaltung überschritt das Importlimit und wurde nicht importiert.",
    ),
    (
        "de",
        "result.omitted.other",
        "{count} ältere Unterhaltungen überschritten das Importlimit und wurden nicht importiert.",
    ),
    (
        "de",
        "result.skipped.one",
        "{count} Unterhaltung konnte nicht importiert werden.",
    ),
    (
        "de",
        "result.skipped.other",
        "{count} Unterhaltungen konnten nicht importiert werden.",
    ),
    (
        "de",
        "error.missing-manifest",
        "Das ist kein DeepSeek-Export: manifest.json fehlt.",
    ),
    (
        "de",
        "error.missing-index",
        "Das ist kein DeepSeek-Export: chat_session_index.json fehlt oder ist unlesbar.",
    ),
    (
        "de",
        "error.unsupported-version",
        "Diese Version des Exportformats wird nicht unterstützt.",
    ),
    (
        "de",
        "error.unreadable-archive",
        "Die Datei ist kein lesbares ZIP-Archiv.",
    ),
    (
        "de",
        "error.no-conversations",
        "Der Export enthält keine importierbaren Unterhaltungen.",
    ),
    (
        "de",
        "error.too-large",
        "Die Datei ist zu groß: Das Limit beträgt {limit}.",
    ),
    (
        "de",
        "error.workspace-not-found",
        "Der gewählte Arbeitsbereich existiert nicht mehr. Wähle einen anderen.",
    ),
    (
        "de",
        "error.busy",
        "Ein anderer Import läuft bereits. Versuche es später erneut.",
    ),
    (
        "de",
        "error.upload-failed",
        "Hochladen fehlgeschlagen: {message}",
    ),
    ("de", "error.unknown", "Import fehlgeschlagen: {message}"),
    ("ru", "action.label", "Импортировать чаты DeepSeek"),
    ("ru", "dialog.title", "Импорт истории чатов DeepSeek"),
    (
        "ru",
        "dialog.description",
        "Выберите ZIP-файл, экспортированный с сайта DeepSeek (deepseek_data-*.zip), и рабочее пространство, в которое попадут сеансы.",
    ),
    ("ru", "dialog.file", "Файл экспорта"),
    ("ru", "dialog.chooseFile", "Выбрать файл…"),
    ("ru", "dialog.changeFile", "Изменить"),
    ("ru", "dialog.workspace", "Рабочее пространство"),
    (
        "ru",
        "dialog.chooseWorkspace",
        "Выбрать рабочее пространство",
    ),
    ("ru", "dialog.cancel", "Отмена"),
    ("ru", "dialog.close", "Закрыть"),
    ("ru", "dialog.import", "Импортировать"),
    ("ru", "dialog.importing", "Импорт…"),
    ("ru", "dialog.importingCount", "Импорт {done}/{total}"),
    ("ru", "dialog.uploading", "Загрузка {percent}%"),
    ("ru", "dialog.done", "Готово"),
    (
        "ru",
        "result.imported.one",
        "Импортировано сеансов: {count}, рабочее пространство {name}.",
    ),
    (
        "ru",
        "result.imported.other",
        "Импортировано сеансов: {count}, рабочее пространство {name}.",
    ),
    (
        "ru",
        "result.omitted.one",
        "Более старые беседы ({count}) превысили лимит импорта и не были импортированы.",
    ),
    (
        "ru",
        "result.omitted.other",
        "Более старые беседы ({count}) превысили лимит импорта и не были импортированы.",
    ),
    (
        "ru",
        "result.skipped.one",
        "Не удалось импортировать бесед: {count}.",
    ),
    (
        "ru",
        "result.skipped.other",
        "Не удалось импортировать бесед: {count}.",
    ),
    (
        "ru",
        "error.missing-manifest",
        "Это не экспорт DeepSeek: отсутствует manifest.json.",
    ),
    (
        "ru",
        "error.missing-index",
        "Это не экспорт DeepSeek: chat_session_index.json отсутствует или не читается.",
    ),
    (
        "ru",
        "error.unsupported-version",
        "Эта версия формата экспорта не поддерживается.",
    ),
    (
        "ru",
        "error.unreadable-archive",
        "Файл не является читаемым ZIP-архивом.",
    ),
    (
        "ru",
        "error.no-conversations",
        "В экспорте нет бесед, которые можно импортировать.",
    ),
    (
        "ru",
        "error.too-large",
        "Файл слишком большой: лимит {limit}.",
    ),
    (
        "ru",
        "error.workspace-not-found",
        "Выбранное рабочее пространство больше не существует. Выберите другое.",
    ),
    (
        "ru",
        "error.busy",
        "Уже выполняется другой импорт. Повторите попытку позже.",
    ),
    ("ru", "error.upload-failed", "Ошибка загрузки: {message}"),
    ("ru", "error.unknown", "Ошибка импорта: {message}"),
    ("pt", "action.label", "Importar conversas do DeepSeek"),
    (
        "pt",
        "dialog.title",
        "Importar histórico de conversas do DeepSeek",
    ),
    (
        "pt",
        "dialog.description",
        "Escolha o arquivo ZIP exportado do site do DeepSeek (deepseek_data-*.zip) e o espaço de trabalho que receberá as sessões.",
    ),
    ("pt", "dialog.file", "Arquivo exportado"),
    ("pt", "dialog.chooseFile", "Escolher arquivo…"),
    ("pt", "dialog.changeFile", "Alterar"),
    ("pt", "dialog.workspace", "Espaço de trabalho"),
    (
        "pt",
        "dialog.chooseWorkspace",
        "Escolher espaço de trabalho",
    ),
    ("pt", "dialog.cancel", "Cancelar"),
    ("pt", "dialog.close", "Fechar"),
    ("pt", "dialog.import", "Importar"),
    ("pt", "dialog.importing", "Importando…"),
    ("pt", "dialog.importingCount", "Importando {done}/{total}"),
    ("pt", "dialog.uploading", "Enviando {percent}%"),
    ("pt", "dialog.done", "Concluído"),
    (
        "pt",
        "result.imported.one",
        "{count} sessão importada no espaço de trabalho {name}.",
    ),
    (
        "pt",
        "result.imported.other",
        "{count} sessões importadas no espaço de trabalho {name}.",
    ),
    (
        "pt",
        "result.omitted.one",
        "{count} conversa mais antiga excedeu o limite de importação e não foi importada.",
    ),
    (
        "pt",
        "result.omitted.other",
        "{count} conversas mais antigas excederam o limite de importação e não foram importadas.",
    ),
    (
        "pt",
        "result.skipped.one",
        "Não foi possível importar {count} conversa.",
    ),
    (
        "pt",
        "result.skipped.other",
        "Não foi possível importar {count} conversas.",
    ),
    (
        "pt",
        "error.missing-manifest",
        "Isto não é uma exportação do DeepSeek: falta o manifest.json.",
    ),
    (
        "pt",
        "error.missing-index",
        "Isto não é uma exportação do DeepSeek: falta o chat_session_index.json ou ele não pode ser lido.",
    ),
    (
        "pt",
        "error.unsupported-version",
        "Esta versão do formato de exportação não é compatível.",
    ),
    (
        "pt",
        "error.unreadable-archive",
        "O arquivo não é um ZIP legível.",
    ),
    (
        "pt",
        "error.no-conversations",
        "A exportação não contém conversas que possam ser importadas.",
    ),
    (
        "pt",
        "error.too-large",
        "O arquivo é grande demais: o limite é {limit}.",
    ),
    (
        "pt",
        "error.workspace-not-found",
        "O espaço de trabalho escolhido não existe mais. Escolha outro.",
    ),
    (
        "pt",
        "error.busy",
        "Outra importação está em andamento. Tente novamente mais tarde.",
    ),
    ("pt", "error.upload-failed", "Falha no envio: {message}"),
    ("pt", "error.unknown", "Falha na importação: {message}"),
];

/// Match a BCP 47/POSIX tag by primary language subtag. Unsupported tags use English,
/// matching the client locale fallback chain.
pub fn language_tag(tag: &str) -> &'static str {
    let primary = tag
        .split(['-', '_', '.'])
        .next()
        .unwrap_or("en")
        .to_ascii_lowercase();
    match primary.as_str() {
        "zh" => "zh",
        "ja" => "ja",
        "es" => "es",
        "fr" => "fr",
        "de" => "de",
        "ru" => "ru",
        "pt" => "pt",
        _ => "en",
    }
}

/// Look up one key in one exact dictionary language.
pub fn lookup_exact(language: &str, key: &str) -> Option<&'static str> {
    MESSAGES
        .iter()
        .find(|&&(l, k, _)| l == language && k == key)
        .map(|&(_, _, message)| message)
}

/// Look up a key with the oracle runtime's English fallback and final key echo.
pub fn lookup(language: &str, key: &str) -> String {
    let language = language_tag(language);
    lookup_exact(language, key)
        .or_else(|| lookup_exact("en", key))
        .unwrap_or(key)
        .to_owned()
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Substitute `{name}` placeholders in one left-to-right pass. Unknown
/// placeholders remain verbatim and substituted text is never rescanned.
pub fn interpolate(template: &str, args: &[(&str, &str)]) -> String {
    let bytes = template.as_bytes();
    let mut out = String::with_capacity(template.len());
    let mut copied = 0;
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] != b'{' {
            at += 1;
            continue;
        }
        let mut end = at + 1;
        while end < bytes.len() && is_word_byte(bytes[end]) {
            end += 1;
        }
        if end == at + 1 || end >= bytes.len() || bytes[end] != b'}' {
            at += 1;
            continue;
        }
        let name = &template[at + 1..end];
        out.push_str(&template[copied..at]);
        match args.iter().find(|(arg, _)| *arg == name) {
            Some((_, value)) => out.push_str(value),
            None => out.push_str(&template[at..=end]),
        }
        at = end + 1;
        copied = at;
    }
    out.push_str(&template[copied..]);
    out
}

/// Locale-owned translator for the importer namespace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImportCopy {
    language: &'static str,
}

impl ImportCopy {
    pub fn new(language_tag_or_locale: &str) -> Self {
        Self {
            language: language_tag(language_tag_or_locale),
        }
    }

    pub const fn language(self) -> &'static str {
        self.language
    }

    pub fn t(self, key: &str) -> String {
        lookup(self.language, key)
    }

    pub fn t_with(self, key: &str, args: &[(&str, &str)]) -> String {
        interpolate(&self.t(key), args)
    }
}

/// Select the explicit `.one` / `.other` key form used by the oracle.
pub fn plural_key(base: &str, count: u64) -> String {
    format!("{base}.{}", if count == 1 { "one" } else { "other" })
}

/// Byte count as compact user-facing size text (`312B`, `4.2KB`, `1.5MB`, `2.4GB`).
pub fn file_size_text(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes}B");
    }
    let kb = bytes as f64 / 1024.0;
    if kb < 1024.0 {
        return format!(
            "{}KB",
            if kb < 10.0 {
                format!("{kb:.1}")
            } else {
                kb.round().to_string()
            }
        );
    }
    let mb = kb / 1024.0;
    if mb < 1024.0 {
        return format!(
            "{}MB",
            if mb < 10.0 {
                format!("{mb:.1}")
            } else {
                mb.round().to_string()
            }
        );
    }
    let gb = mb / 1024.0;
    format!(
        "{}GB",
        if gb < 10.0 {
            format!("{gb:.1}")
        } else {
            gb.round().to_string()
        }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dictionaries_have_complete_key_sets() {
        let zh: std::collections::BTreeSet<_> = MESSAGES
            .iter()
            .filter(|&&(l, _, _)| l == "zh")
            .map(|&(_, k, _)| k)
            .collect();
        assert_eq!(zh.len(), 31);
        for language in ["en", "ja", "es", "fr", "de", "ru", "pt"] {
            let keys: std::collections::BTreeSet<_> = MESSAGES
                .iter()
                .filter(|&&(l, _, _)| l == language)
                .map(|&(_, k, _)| k)
                .collect();
            assert_eq!(keys, zh, "{language}");
        }
    }

    #[test]
    fn exact_oracle_copy_and_fallback() {
        assert_eq!(lookup("en", "action.label"), "Import DeepSeek chats");
        assert_eq!(lookup("zh-CN", "dialog.title"), "导入 DeepSeek 会话记录");
        assert_eq!(lookup("unknown", "missing.key"), "missing.key");
    }

    #[test]
    fn interpolation_is_single_pass() {
        assert_eq!(
            interpolate("{a} {missing} {b}", &[("a", "{b}"), ("b", "x")]),
            "{b} {missing} x"
        );
    }

    #[test]
    fn file_size_matches_compact_units() {
        assert_eq!(file_size_text(312), "312B");
        assert_eq!(file_size_text(4_300), "4.2KB");
        assert_eq!(file_size_text(1_572_864), "1.5MB");
        assert_eq!(file_size_text(2_577_000_000), "2.4GB");
    }
}
