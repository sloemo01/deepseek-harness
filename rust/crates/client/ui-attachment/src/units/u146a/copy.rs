use dsh_ui_prelude::Locale;

// Exact conversation-namespace rows used by this plugin, copied from the
// generated ui-prelude locale table so this unit also works without an app catalog.
const MESSAGES: &[(&str, &str, &str)] = &[
    ("en", "attachment.pending", "Pending attachments"),
    ("zh", "attachment.pending", "待发送附件"),
    ("ja", "attachment.pending", "保留中の添付ファイル"),
    ("es", "attachment.pending", "Anexos pendientes"),
    ("fr", "attachment.pending", "Pièces jointes en attente"),
    ("de", "attachment.pending", "Ausstehende Anhänge"),
    ("ru", "attachment.pending", "Ожидающие вложения"),
    ("pt", "attachment.pending", "Anexos pendentes"),
    ("en", "attachment.scrollLeft", "Scroll attachments left"),
    ("zh", "attachment.scrollLeft", "向左滚动附件"),
    (
        "ja",
        "attachment.scrollLeft",
        "添付ファイルを左にスクロール",
    ),
    (
        "es",
        "attachment.scrollLeft",
        "Desplazar archivos adjuntos hacia la izquierda",
    ),
    (
        "fr",
        "attachment.scrollLeft",
        "Faire défiler les pièces jointes vers la gauche",
    ),
    ("de", "attachment.scrollLeft", "Anhänge nach links scrollen"),
    ("ru", "attachment.scrollLeft", "Прокрутить вложения влево"),
    (
        "pt",
        "attachment.scrollLeft",
        "Rolar anexos para a esquerda",
    ),
    ("en", "attachment.scrollRight", "Scroll attachments right"),
    ("zh", "attachment.scrollRight", "向右滚动附件"),
    (
        "ja",
        "attachment.scrollRight",
        "添付ファイルを右にスクロール",
    ),
    (
        "es",
        "attachment.scrollRight",
        "Desplazar archivos adjuntos hacia la derecha",
    ),
    (
        "fr",
        "attachment.scrollRight",
        "Faire défiler les pièces jointes vers la droite",
    ),
    (
        "de",
        "attachment.scrollRight",
        "Anhänge nach rechts scrollen",
    ),
    ("ru", "attachment.scrollRight", "Прокрутить вложения вправо"),
    (
        "pt",
        "attachment.scrollRight",
        "Rolar os anexos para a direita",
    ),
    (
        "en",
        "attachment.dropTitle",
        "Drag files or images here to add them",
    ),
    ("zh", "attachment.dropTitle", "文件或图片拖动到此处即可添加"),
    (
        "ja",
        "attachment.dropTitle",
        "ファイルや画像をここにドラッグして追加",
    ),
    (
        "es",
        "attachment.dropTitle",
        "Arrastre archivos o imágenes aquí para agregarlos",
    ),
    (
        "fr",
        "attachment.dropTitle",
        "Faites glisser des fichiers ou des images ici pour les ajouter",
    ),
    (
        "de",
        "attachment.dropTitle",
        "Ziehen Sie Dateien oder Bilder hierher, um sie hinzuzufügen",
    ),
    (
        "ru",
        "attachment.dropTitle",
        "Перетащите файлы или изображения сюда, чтобы добавить их.",
    ),
    (
        "pt",
        "attachment.dropTitle",
        "Arraste arquivos ou imagens aqui para adicioná-los",
    ),
    (
        "en",
        "attachment.dropDesc",
        "Image limit: up to {count} images, {size} each",
    ),
    (
        "zh",
        "attachment.dropDesc",
        "图片限制：最多 {count} 张，每张 {size}",
    ),
    (
        "ja",
        "attachment.dropDesc",
        "画像の上限: 最大{count}枚、各{size}",
    ),
    (
        "es",
        "attachment.dropDesc",
        "Límite de imágenes: hasta imágenes {count}, {size} cada una",
    ),
    (
        "fr",
        "attachment.dropDesc",
        "Limite d'images : jusqu'à des images {count}, {size} chacune",
    ),
    (
        "de",
        "attachment.dropDesc",
        "Bildbeschränkung: bis zu {count} Bilder, jeweils {size}",
    ),
    (
        "ru",
        "attachment.dropDesc",
        "Ограничение изображений: до изображений {count}, по {size} каждое.",
    ),
    (
        "pt",
        "attachment.dropDesc",
        "Limite de imagens: até {count} imagens, {size} cada",
    ),
    (
        "en",
        "attachment.dropBlocked",
        "Files and images cannot be added right now",
    ),
    ("zh", "attachment.dropBlocked", "当前无法添加文件或图片"),
    (
        "ja",
        "attachment.dropBlocked",
        "現在ファイルや画像を追加できません",
    ),
    (
        "es",
        "attachment.dropBlocked",
        "No se pueden agregar archivos e imágenes en este momento",
    ),
    (
        "fr",
        "attachment.dropBlocked",
        "Les fichiers et les images ne peuvent pas être ajoutés pour le moment",
    ),
    (
        "de",
        "attachment.dropBlocked",
        "Dateien und Bilder können derzeit nicht hinzugefügt werden",
    ),
    (
        "ru",
        "attachment.dropBlocked",
        "Файлы и изображения не могут быть добавлены прямо сейчас.",
    ),
    (
        "pt",
        "attachment.dropBlocked",
        "Arquivos e imagens não podem ser adicionados no momento",
    ),
    ("en", "image.pending", "Pending images"),
    ("zh", "image.pending", "待发送图片"),
    ("ja", "image.pending", "保留中の画像"),
    ("es", "image.pending", "Imágenes pendientes"),
    ("fr", "image.pending", "Images en attente"),
    ("de", "image.pending", "Ausstehende Bilder"),
    ("ru", "image.pending", "Ожидающие изображения"),
    ("pt", "image.pending", "Imagens pendentes"),
    ("en", "image.openOriginal", "View original"),
    ("zh", "image.openOriginal", "查看原图"),
    ("ja", "image.openOriginal", "元の画像を表示"),
    ("es", "image.openOriginal", "Ver original"),
    ("fr", "image.openOriginal", "Voir l'original"),
    ("de", "image.openOriginal", "Original ansehen"),
    ("ru", "image.openOriginal", "Посмотреть оригинал"),
    ("pt", "image.openOriginal", "Ver original"),
    (
        "en",
        "image.openOriginalLabel",
        "{label}, click to view original",
    ),
    ("zh", "image.openOriginalLabel", "{label}，点击查看原图"),
    (
        "ja",
        "image.openOriginalLabel",
        "{label}、クリックで元の画像を表示",
    ),
    (
        "es",
        "image.openOriginalLabel",
        "{label}, haga clic para ver el original",
    ),
    (
        "fr",
        "image.openOriginalLabel",
        "{label}, cliquez pour voir l'original",
    ),
    (
        "de",
        "image.openOriginalLabel",
        "{label}, klicken Sie, um das Original anzuzeigen",
    ),
    (
        "ru",
        "image.openOriginalLabel",
        "{label}, нажмите, чтобы посмотреть оригинал",
    ),
    (
        "pt",
        "image.openOriginalLabel",
        "{label}, clique para ver o original",
    ),
    ("en", "image.remove", "Remove image {name}"),
    ("zh", "image.remove", "移除图片 {name}"),
    ("ja", "image.remove", "画像{name}を削除"),
    ("es", "image.remove", "Eliminar imagen {name}"),
    ("fr", "image.remove", "Supprimer l'image {name}"),
    ("de", "image.remove", "Bild {name} entfernen"),
    ("ru", "image.remove", "Удалить изображение {name}"),
    ("pt", "image.remove", "Remover imagem {name}"),
    ("en", "image.original", "Original image"),
    ("zh", "image.original", "原图"),
    ("ja", "image.original", "元の画像"),
    ("es", "image.original", "imagen original"),
    ("fr", "image.original", "Image originale"),
    ("de", "image.original", "Originalbild"),
    ("ru", "image.original", "Исходное изображение"),
    ("pt", "image.original", "Imagem original"),
    ("en", "image.label", "Image"),
    ("zh", "image.label", "图片"),
    ("ja", "image.label", "画像"),
    ("es", "image.label", "Imagen"),
    ("fr", "image.label", "Images"),
    ("de", "image.label", "Bild"),
    ("ru", "image.label", "Изображение"),
    ("pt", "image.label", "Imagem"),
    (
        "en",
        "image.loadFailed",
        "Image failed to load; click to retry",
    ),
    ("zh", "image.loadFailed", "图片加载失败，点击重试"),
    (
        "ja",
        "image.loadFailed",
        "画像を読み込めませんでした。クリックで再試行",
    ),
    (
        "es",
        "image.loadFailed",
        "La imagen no se pudo cargar; haga clic para volver a intentar",
    ),
    (
        "fr",
        "image.loadFailed",
        "L'image n'a pas pu être chargée ; cliquez pour réessayer",
    ),
    (
        "de",
        "image.loadFailed",
        "Bild konnte nicht geladen werden; Klicken Sie, um es noch einmal zu versuchen",
    ),
    (
        "ru",
        "image.loadFailed",
        "Изображение не удалось загрузить; нажмите, чтобы повторить попытку",
    ),
    (
        "pt",
        "image.loadFailed",
        "A imagem não foi carregada; clique para tentar novamente",
    ),
    ("en", "image.loading", "Loading image…"),
    ("zh", "image.loading", "图片加载中…"),
    ("ja", "image.loading", "画像を読み込み中…"),
    ("es", "image.loading", "Cargando imagen…"),
    ("fr", "image.loading", "Chargement de l'image…"),
    ("de", "image.loading", "Bild wird geladen…"),
    ("ru", "image.loading", "Загрузка изображения…"),
    ("pt", "image.loading", "Carregando imagem…"),
    ("en", "image.preview", "Original image preview"),
    ("zh", "image.preview", "原图预览"),
    ("ja", "image.preview", "元の画像のプレビュー"),
    ("es", "image.preview", "Vista previa de la imagen original"),
    ("fr", "image.preview", "Aperçu de l'image originale"),
    ("de", "image.preview", "Originalbildvorschau"),
    (
        "ru",
        "image.preview",
        "Предварительный просмотр исходного изображения",
    ),
    ("pt", "image.preview", "Visualização da imagem original"),
    ("en", "image.closePreview", "Close original image preview"),
    ("zh", "image.closePreview", "关闭原图预览"),
    ("ja", "image.closePreview", "元の画像のプレビューを閉じる"),
    (
        "es",
        "image.closePreview",
        "Cerrar vista previa de la imagen original",
    ),
    (
        "fr",
        "image.closePreview",
        "Fermer l'aperçu de l'image d'origine",
    ),
    ("de", "image.closePreview", "Originalbildvorschau schließen"),
    (
        "ru",
        "image.closePreview",
        "Закрыть предварительный просмотр исходного изображения",
    ),
    (
        "pt",
        "image.closePreview",
        "Fechar visualização da imagem original",
    ),
    ("en", "file.pending", "Pending files"),
    ("zh", "file.pending", "待发送文件"),
    ("ja", "file.pending", "保留中のファイル"),
    ("es", "file.pending", "Archivos pendientes"),
    ("fr", "file.pending", "Fichiers en attente"),
    ("de", "file.pending", "Ausstehende Dateien"),
    ("ru", "file.pending", "Ожидающие файлы"),
    ("pt", "file.pending", "Arquivos pendentes"),
    ("en", "file.label", "File"),
    ("zh", "file.label", "文件"),
    ("ja", "file.label", "ファイル"),
    ("es", "file.label", "Archivo"),
    ("fr", "file.label", "Fichier"),
    ("de", "file.label", "Datei"),
    ("ru", "file.label", "Файл"),
    ("pt", "file.label", "Arquivo"),
    ("en", "file.remove", "Remove file {name}"),
    ("zh", "file.remove", "移除文件 {name}"),
    ("ja", "file.remove", "ファイル{name}を削除"),
    ("es", "file.remove", "Eliminar archivo {name}"),
    ("fr", "file.remove", "Supprimer le fichier {name}"),
    ("de", "file.remove", "Datei {name} entfernen"),
    ("ru", "file.remove", "Удалить файл {name}"),
    ("pt", "file.remove", "Remover arquivo {name}"),
    ("en", "file.uploading", "Uploading…"),
    ("zh", "file.uploading", "上传中…"),
    ("ja", "file.uploading", "アップロード中…"),
    ("es", "file.uploading", "Subiendo…"),
    ("fr", "file.uploading", "Téléchargement…"),
    ("de", "file.uploading", "Hochladen…"),
    ("ru", "file.uploading", "Загрузка…"),
    ("pt", "file.uploading", "Fazendo upload…"),
    ("en", "file.uploadFailed", "Upload failed; click to retry"),
    ("zh", "file.uploadFailed", "上传失败，点击重试"),
    (
        "ja",
        "file.uploadFailed",
        "アップロードに失敗しました。クリックで再試行",
    ),
    (
        "es",
        "file.uploadFailed",
        "La carga falló; haga clic para volver a intentar",
    ),
    (
        "fr",
        "file.uploadFailed",
        "Échec du téléchargement ; cliquez pour réessayer",
    ),
    (
        "de",
        "file.uploadFailed",
        "Hochladen fehlgeschlagen; Klicken Sie, um es noch einmal zu versuchen",
    ),
    (
        "ru",
        "file.uploadFailed",
        "Загрузка не удалась; нажмите, чтобы повторить попытку",
    ),
    (
        "pt",
        "file.uploadFailed",
        "Falha no upload; clique para tentar novamente",
    ),
    ("en", "file.retry", "Retry uploading {name}"),
    ("zh", "file.retry", "重试上传 {name}"),
    ("ja", "file.retry", "{name}のアップロードを再試行"),
    ("es", "file.retry", "Reintente cargar {name}"),
    ("fr", "file.retry", "Réessayez de télécharger {name}"),
    (
        "de",
        "file.retry",
        "Versuchen Sie erneut, {name} hochzuladen",
    ),
    ("ru", "file.retry", "Повторите загрузку {name}."),
    ("pt", "file.retry", "Tente fazer upload novamente {name}"),
];

pub(super) fn message(locale: Locale, key: &str) -> &'static str {
    let language = locale.code();
    [language, "en", "zh"]
        .iter()
        .find_map(|language| {
            MESSAGES
                .iter()
                .find(|(row_language, row_key, _)| row_language == language && *row_key == key)
                .map(|(_, _, message)| *message)
        })
        .unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attachment_copy_matches_the_oracle_rows() {
        assert_eq!(
            message(Locale::En, "attachment.pending"),
            "Pending attachments"
        );
        assert_eq!(message(Locale::Zh, "file.pending"), "待发送文件");
        assert_eq!(
            message(Locale::En, "image.openOriginalLabel"),
            "{label}, click to view original"
        );
        assert_eq!(message(Locale::Pt, "image.loading"), "Carregando imagem…");
    }
}
