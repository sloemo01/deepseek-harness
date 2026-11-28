//! Original-file action labels and completion feedback.

use dsh_ui_prelude::Locale;

/// Dynamic locale namespace registered by the client plugin.
pub const NAMESPACE: &str = "fileActions";

/// File-action dictionary keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileActionKey {
    Finder,
    Reveal,
    SaveAs,
    Copied,
    CopyImage,
    Download,
    SaveFailed,
    CopyFailed,
    Saved,
    DownloadStarted,
    Downloaded,
    RevealError,
}

impl FileActionKey {
    pub const ALL: [Self; 12] = [
        Self::Finder,
        Self::Reveal,
        Self::SaveAs,
        Self::Copied,
        Self::CopyImage,
        Self::Download,
        Self::SaveFailed,
        Self::CopyFailed,
        Self::Saved,
        Self::DownloadStarted,
        Self::Downloaded,
        Self::RevealError,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Finder => "menu.finder",
            Self::Reveal => "menu.reveal",
            Self::SaveAs => "menu.saveAs",
            Self::Copied => "menu.copied",
            Self::CopyImage => "menu.copyImage",
            Self::Download => "menu.download",
            Self::SaveFailed => "menu.saveFailed",
            Self::CopyFailed => "menu.copyFailed",
            Self::Saved => "menu.saved",
            Self::DownloadStarted => "menu.downloadStarted",
            Self::Downloaded => "menu.downloaded",
            Self::RevealError => "path.revealError",
        }
    }
}

const fn zh(key: FileActionKey) -> &'static str {
    match key {
        FileActionKey::Finder => "在 Finder 显示",
        FileActionKey::Reveal => "在文件夹显示",
        FileActionKey::SaveAs => "另存为…",
        FileActionKey::Copied => "已复制",
        FileActionKey::CopyImage => "复制图片",
        FileActionKey::Download => "下载",
        FileActionKey::SaveFailed => "无法保存文件，请检查源文件和目标位置后重试",
        FileActionKey::CopyFailed => "无法复制，请检查内容是否可用后重试",
        FileActionKey::Saved => "已保存",
        FileActionKey::DownloadStarted => "已开始下载",
        FileActionKey::Downloaded => "下载完成",
        FileActionKey::RevealError => "无法显示文件位置，请重试",
    }
}

const fn en(key: FileActionKey) -> &'static str {
    match key {
        FileActionKey::Finder => "Show in Finder",
        FileActionKey::Reveal => "Show in folder",
        FileActionKey::SaveAs => "Save as…",
        FileActionKey::Copied => "Copied",
        FileActionKey::CopyImage => "Copy image",
        FileActionKey::Download => "Download",
        FileActionKey::SaveFailed => {
            "Could not save. Check the source and destination, then retry."
        }
        FileActionKey::CopyFailed => {
            "Could not copy. Check that the content is available, then retry."
        }
        FileActionKey::Saved => "Saved",
        FileActionKey::DownloadStarted => "Download started",
        FileActionKey::Downloaded => "Download complete",
        FileActionKey::RevealError => "Could not show the file location. Try again.",
    }
}

const fn ja(key: FileActionKey) -> &'static str {
    match key {
        FileActionKey::Finder => "Finder に表示",
        FileActionKey::Reveal => "フォルダーに表示",
        FileActionKey::SaveAs => "名前を付けて保存…",
        FileActionKey::Copied => "コピーしました",
        FileActionKey::CopyImage => "画像をコピー",
        FileActionKey::Download => "ダウンロード",
        FileActionKey::SaveFailed => {
            "保存できません。元のファイルと保存先を確認して再試行してください。"
        }
        FileActionKey::CopyFailed => "コピーできません。内容を確認して再試行してください。",
        FileActionKey::Saved => "保存しました",
        FileActionKey::DownloadStarted => "ダウンロードを開始しました",
        FileActionKey::Downloaded => "ダウンロードしました",
        FileActionKey::RevealError => {
            "ファイルの場所を表示できませんでした。もう一度お試しください。"
        }
    }
}

const fn es(key: FileActionKey) -> &'static str {
    match key {
        FileActionKey::Finder => "Mostrar en Finder",
        FileActionKey::Reveal => "Mostrar en la carpeta",
        FileActionKey::SaveAs => "Guardar como…",
        FileActionKey::Copied => "Copiado",
        FileActionKey::CopyImage => "Copiar imagen",
        FileActionKey::Download => "Descargar",
        FileActionKey::SaveFailed => {
            "No se pudo guardar. Compruebe el origen y el destino e inténtelo de nuevo."
        }
        FileActionKey::CopyFailed => {
            "No se pudo copiar. Compruebe que el contenido esté disponible e inténtelo de nuevo."
        }
        FileActionKey::Saved => "Guardado",
        FileActionKey::DownloadStarted => "Descarga iniciada",
        FileActionKey::Downloaded => "Descarga completada",
        FileActionKey::RevealError => {
            "No se pudo mostrar la ubicación del archivo. Intentar otra vez."
        }
    }
}

const fn fr(key: FileActionKey) -> &'static str {
    match key {
        FileActionKey::Finder => "Afficher dans le Finder",
        FileActionKey::Reveal => "Afficher dans le dossier",
        FileActionKey::SaveAs => "Enregistrer sous…",
        FileActionKey::Copied => "Copié",
        FileActionKey::CopyImage => "Copier l’image",
        FileActionKey::Download => "Télécharger",
        FileActionKey::SaveFailed => {
            "Impossible d’enregistrer. Vérifiez la source et la destination, puis réessayez."
        }
        FileActionKey::CopyFailed => {
            "Impossible de copier. Vérifiez que le contenu est disponible, puis réessayez."
        }
        FileActionKey::Saved => "Enregistré",
        FileActionKey::DownloadStarted => "Téléchargement démarré",
        FileActionKey::Downloaded => "Téléchargement terminé",
        FileActionKey::RevealError => {
            "Impossible d'afficher l'emplacement du fichier. Essayer à nouveau."
        }
    }
}

const fn de(key: FileActionKey) -> &'static str {
    match key {
        FileActionKey::Finder => "Im Finder anzeigen",
        FileActionKey::Reveal => "Im Ordner anzeigen",
        FileActionKey::SaveAs => "Speichern unter…",
        FileActionKey::Copied => "Kopiert",
        FileActionKey::CopyImage => "Bild kopieren",
        FileActionKey::Download => "Herunterladen",
        FileActionKey::SaveFailed => {
            "Speichern fehlgeschlagen. Prüfen Sie Quelle und Ziel und versuchen Sie es erneut."
        }
        FileActionKey::CopyFailed => {
            "Kopieren fehlgeschlagen. Prüfen Sie, ob der Inhalt verfügbar ist, und versuchen Sie es erneut."
        }
        FileActionKey::Saved => "Gespeichert",
        FileActionKey::DownloadStarted => "Download gestartet",
        FileActionKey::Downloaded => "Download abgeschlossen",
        FileActionKey::RevealError => {
            "Der Dateispeicherort konnte nicht angezeigt werden. Versuchen Sie es erneut."
        }
    }
}

const fn ru(key: FileActionKey) -> &'static str {
    match key {
        FileActionKey::Finder => "Показать в Finder",
        FileActionKey::Reveal => "Показать в папке",
        FileActionKey::SaveAs => "Сохранить как…",
        FileActionKey::Copied => "Скопировано",
        FileActionKey::CopyImage => "Копировать изображение",
        FileActionKey::Download => "Скачать",
        FileActionKey::SaveFailed => {
            "Не удалось сохранить. Проверьте источник и место сохранения и повторите попытку."
        }
        FileActionKey::CopyFailed => {
            "Не удалось скопировать. Проверьте доступность содержимого и повторите попытку."
        }
        FileActionKey::Saved => "Сохранено",
        FileActionKey::DownloadStarted => "Скачивание началось",
        FileActionKey::Downloaded => "Скачивание завершено",
        FileActionKey::RevealError => {
            "Не удалось показать местоположение файла. Попробуйте еще раз."
        }
    }
}

const fn pt(key: FileActionKey) -> &'static str {
    match key {
        FileActionKey::Finder => "Mostrar no Finder",
        FileActionKey::Reveal => "Mostrar na pasta",
        FileActionKey::SaveAs => "Salvar como…",
        FileActionKey::Copied => "Copiado",
        FileActionKey::CopyImage => "Copiar imagem",
        FileActionKey::Download => "Baixar",
        FileActionKey::SaveFailed => {
            "Não foi possível salvar. Verifique a origem e o destino e tente novamente."
        }
        FileActionKey::CopyFailed => {
            "Não foi possível copiar. Verifique se o conteúdo está disponível e tente novamente."
        }
        FileActionKey::Saved => "Salvo",
        FileActionKey::DownloadStarted => "Download iniciado",
        FileActionKey::Downloaded => "Download concluído",
        FileActionKey::RevealError => {
            "Não foi possível mostrar o local do arquivo. Tente novamente."
        }
    }
}

/// Resolve locale-owned copy. There is no cross-locale fallback inside this
/// namespace because every language defines the complete key set.
pub const fn lookup(locale: Locale, key: FileActionKey) -> &'static str {
    match locale {
        Locale::Zh => zh(key),
        Locale::En => en(key),
        Locale::Ja => ja(key),
        Locale::Es => es(key),
        Locale::Fr => fr(key),
        Locale::De => de(key),
        Locale::Ru => ru(key),
        Locale::Pt => pt(key),
    }
}

/// The contribution keys registered in the keyed `contextMenu.icon` slot.
pub const ICON_COPY_KEY: &str = "file-actions.copy";
pub const ICON_DOWNLOAD_KEY: &str = "file-actions.download";
pub const ICON_SAVE_KEY: &str = "file-actions.save";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_has_exact_english_shape() {
        assert_eq!(lookup(Locale::En, FileActionKey::SaveAs), "Save as…");
        assert_eq!(lookup(Locale::Zh, FileActionKey::Copied), "已复制");
        for locale in Locale::ALL {
            for key in FileActionKey::ALL {
                assert!(!lookup(locale, key).is_empty());
            }
        }
    }
}
