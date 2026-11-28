//! Plugin metadata dictionaries shipped in `locale/*.json` by the TypeScript
//! package. They are data rather than runtime behavior in the host plugin, but
//! inventory and plugin-market surfaces consume the same title/description
//! pairs, so the native port preserves them verbatim.

/// Languages for which the TypeScript package ships metadata.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MetadataLocale {
    Zh,
    En,
    Ja,
    Es,
    Fr,
    De,
    Ru,
    Pt,
}

impl MetadataLocale {
    pub const ALL: [Self; 8] = [
        Self::Zh,
        Self::En,
        Self::Ja,
        Self::Es,
        Self::Fr,
        Self::De,
        Self::Ru,
        Self::Pt,
    ];

    pub fn code(self) -> &'static str {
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
}

/// Exact `meta` object in one locale JSON file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PluginMetadata {
    pub title: &'static str,
    pub description: &'static str,
}

/// Metadata lookup; every shipped dictionary is complete.
pub fn metadata(locale: MetadataLocale) -> PluginMetadata {
    match locale {
        MetadataLocale::Zh => PluginMetadata {
            title: "前端静态资源服务",
            description: "提供 Web 单页应用的入口与静态资源，拒绝路径越界并为缺失资源返回 404。",
        },
        MetadataLocale::En => PluginMetadata {
            title: "Static frontend server",
            description: "Serve the Web application's entry page and static files, reject paths outside their directory, and return 404 for missing resources.",
        },
        MetadataLocale::Ja => PluginMetadata {
            title: "静的フロントエンドサーバー",
            description: "Web SPA の入口と静的リソースを配信し、ディレクトリ外へのアクセスを拒否し、存在しないリソースには 404 を返します。",
        },
        MetadataLocale::Es => PluginMetadata {
            title: "Servidor front-end estático",
            description: "Sirve la página de entrada de la aplicación web y los archivos estáticos, rechaza las rutas fuera de su directorio y devuelve 404 para los recursos faltantes.",
        },
        MetadataLocale::Fr => PluginMetadata {
            title: "Serveur frontal statique",
            description: "Servir la page d'entrée et les fichiers statiques de l'application Web, rejeter les chemins en dehors de leur répertoire et renvoyer 404 pour les ressources manquantes.",
        },
        MetadataLocale::De => PluginMetadata {
            title: "Statischer Frontend-Server",
            description: "Stellen Sie die Einstiegsseite und statische Dateien der Webanwendung bereit, lehnen Sie Pfade außerhalb ihres Verzeichnisses ab und geben Sie 404 für fehlende Ressourcen zurück.",
        },
        MetadataLocale::Ru => PluginMetadata {
            title: "Статический интерфейсный сервер",
            description: "Обслуживать входную страницу веб-приложения и статические файлы, отклонять пути за пределами их каталога и возвращать 404 для отсутствующих ресурсов.",
        },
        MetadataLocale::Pt => PluginMetadata {
            title: "Servidor front-end estático",
            description: "Sirva a página de entrada e os arquivos estáticos do aplicativo Web, rejeite caminhos fora de seu diretório e retorne 404 para recursos ausentes.",
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_locale_has_nonempty_metadata() {
        for locale in MetadataLocale::ALL {
            let meta = metadata(locale);
            assert!(!meta.title.is_empty(), "{}", locale.code());
            assert!(!meta.description.is_empty(), "{}", locale.code());
        }
    }
}
