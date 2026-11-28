//! Package composition and plugin metadata mirrored from the oracle manifest.

/// npm package name used in Cordis composition.
pub const PACKAGE_NAME: &str = "@deepseek-ai/dsh-client-file-upload";
/// Composition id shown in the package README example.
pub const PLUGIN_ID: &str = "file-upload";
/// Browser platform declared by the oracle package metadata.
pub const CLIENT_PLATFORM: &str = "web";
/// The browser plugin is mounted immediately.
pub const CLIENT_IMMEDIATELY: bool = true;
/// Client module-graph injection declared by `package.json`.
pub const CLIENT_PACKAGE_INJECT: &[&str] = &["@deepseek-ai/dsh-api-remotes"];

/// Localized plugin-manager metadata.  English intentionally has no
/// description in the oracle locale files.
pub struct PluginLocaleMetadata {
    pub locale: &'static str,
    pub title: &'static str,
    pub description: Option<&'static str>,
}

pub const PLUGIN_LOCALE_METADATA: &[PluginLocaleMetadata] = &[
    PluginLocaleMetadata {
        locale: "de",
        title: "Datei-Upload",
        description: Some(
            "Laden Sie Dateien vom Browser in die aktuelle Sitzung hoch, um sie von Nachrichten und Tools zu verwenden.",
        ),
    },
    PluginLocaleMetadata {
        locale: "en",
        title: "file-upload",
        description: None,
    },
    PluginLocaleMetadata {
        locale: "es",
        title: "Carga de archivos",
        description: Some(
            "Cargue archivos desde el navegador a la sesión actual para utilizarlos en mensajes y herramientas.",
        ),
    },
    PluginLocaleMetadata {
        locale: "fr",
        title: "Téléchargement de fichiers",
        description: Some(
            "Téléchargez des fichiers du navigateur vers la session en cours pour les utiliser par les messages et les outils.",
        ),
    },
    PluginLocaleMetadata {
        locale: "ja",
        title: "ファイルアップロード",
        description: Some(
            "ブラウザ内のファイルを現在のセッションにアップロードし、メッセージやツールで使用できるようにします。",
        ),
    },
    PluginLocaleMetadata {
        locale: "pt",
        title: "Carregamento de arquivo",
        description: Some(
            "Carregue arquivos do navegador para a sessão atual para uso por mensagens e ferramentas.",
        ),
    },
    PluginLocaleMetadata {
        locale: "ru",
        title: "Загрузка файла",
        description: Some(
            "Загружайте файлы из браузера в текущий сеанс для использования сообщениями и инструментами.",
        ),
    },
    PluginLocaleMetadata {
        locale: "zh",
        title: "文件上传",
        description: Some("将浏览器中的文件上传到当前会话，供消息和工具使用。"),
    },
];
