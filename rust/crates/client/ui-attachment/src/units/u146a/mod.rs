//! Attachment drop intake, draft rail behavior, and message-image presentation state.
//!
//! The TypeScript implementation splits these rules across React components and DOM
//! listeners. This unit keeps the behavioral decisions platform-neutral here and
//! isolates GPUI composition in `view.rs`.

mod copy;
mod view;

use std::collections::BTreeSet;

use dsh_prelude::{anyhow, futures::future::LocalBoxFuture};
use dsh_ui_prelude::Locale;

pub use view::{
    Attachment, AttachmentEvent, AttachmentView, MessageImageGallery, Presentation, Upload,
};

use copy::message;

pub const COMPOSER_SLOT: &str = "conversation.input.attachments";
pub const IMAGE_FACTORY: &str = "conversation.images.content";
pub const IMAGE_SLOTS: [&str; 4] = [
    "conversation.chat.message.images",
    "conversation.chat.user.images",
    "conversation.trajectory.images",
    "tool.call.images",
];

/// Browser transfer marker shared with `dsh-util-file-drag`.
pub const FILE_DRAG_TOKEN_TYPE: &str = "application/x-dsh-file";

/// Registration record matching `client/index.ts` for a future native slot integration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlotRegistration {
    pub name: &'static str,
    pub priority: i32,
    pub factory: bool,
}

/// The exact registration surface owned by the attachment presentation plugin.
pub fn slot_registrations() -> [SlotRegistration; 5] {
    [
        SlotRegistration {
            name: COMPOSER_SLOT,
            priority: 0,
            factory: false,
        },
        SlotRegistration {
            name: IMAGE_SLOTS[0],
            priority: 100,
            factory: false,
        },
        SlotRegistration {
            name: IMAGE_SLOTS[1],
            priority: 100,
            factory: false,
        },
        SlotRegistration {
            name: IMAGE_SLOTS[2],
            priority: 100,
            factory: false,
        },
        SlotRegistration {
            name: IMAGE_SLOTS[3],
            priority: 100,
            factory: false,
        },
    ]
}

/// The host half intentionally has no behavior (`src/index.ts`).
pub fn host_apply() {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drag {
    Unrelated,
    ExternalFiles,
    InternalImage,
}

impl Drag {
    fn recognized(self, over_composer: bool) -> bool {
        match self {
            Self::Unrelated => false,
            Self::ExternalFiles => true,
            Self::InternalImage => over_composer,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Dropped<T> {
    pub item: T,
    pub directory: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Intake<T> {
    Ignore,
    Handled(Vec<Dropped<T>>),
}

/// One browser `DataTransferItem`, reduced to the facts used by drop intake.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransferItem {
    pub file: bool,
    /// `None` means the entry API is absent or returned no entry.
    pub directory: Option<bool>,
}

/// Indices into the ordered file list whose entries are directories.
///
/// This preserves the browser entry-api pairing rule: only file-kind items consume
/// an index into `dataTransfer.files`, and browsers without `webkitGetAsEntry`
/// report no directories.
pub fn dropped_directory_indices(items: &[TransferItem], file_count: usize) -> BTreeSet<usize> {
    let mut directories = BTreeSet::new();
    let mut file_index = 0usize;
    for item in items {
        if !item.file {
            continue;
        }
        let index = file_index;
        file_index += 1;
        if item.directory == Some(true) && index < file_count {
            directories.insert(index);
        }
    }
    directories
}

/// Whether a transfer is accepted for attachment processing.
///
/// Internal image drags count only over the composer card; external file drags are
/// document-wide. Unrelated mime types keep their native behavior.
pub fn transfer_drag(types: &[&str], over_composer: bool) -> Drag {
    let files = types.iter().any(|kind| *kind == "Files");
    let internal = types.iter().any(|kind| *kind == FILE_DRAG_TOKEN_TYPE);
    if !files && !internal {
        return Drag::Unrelated;
    }
    if internal && !over_composer {
        return Drag::Unrelated;
    }
    if internal {
        Drag::InternalImage
    } else {
        Drag::ExternalFiles
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropEffect {
    Copy,
    None,
}

/// The drag-over effect published for a recognized attachment transfer.
pub fn drop_effect(can_accept: bool) -> DropEffect {
    if can_accept {
        DropEffect::Copy
    } else {
        DropEffect::None
    }
}

/// Viewport-edge test from the document `dragleave` reset rule.
pub fn left_viewport(
    client_x: f32,
    client_y: f32,
    viewport_width: f32,
    viewport_height: f32,
) -> bool {
    client_x <= 0. || client_y <= 0. || client_x >= viewport_width || client_y >= viewport_height
}

/// Whether a nonempty intake is forwarded to the owner's add-files callback.
pub fn forward_dropped<T>(files: &[Dropped<T>]) -> bool {
    !files.is_empty()
}

#[derive(Default)]
pub struct Surface {
    drag_depth: usize,
    overlay: bool,
    preview: Option<String>,
}

impl Surface {
    pub fn enter(&mut self, drag: Drag, over_composer: bool) -> bool {
        if !drag.recognized(over_composer) {
            return false;
        }
        self.drag_depth += 1;
        self.overlay |= drag == Drag::ExternalFiles;
        true
    }

    pub fn leave(&mut self, drag: Drag, over_composer: bool, left_window: bool) {
        if drag.recognized(over_composer) {
            self.drag_depth = self.drag_depth.saturating_sub(1);
            if self.drag_depth == 0 || left_window {
                self.reset_drag();
            }
        }
    }

    pub fn reset_drag(&mut self) {
        self.drag_depth = 0;
        self.overlay = false;
    }

    pub fn overlay(&self) -> bool {
        self.overlay
    }

    pub fn intake<T>(
        &mut self,
        drag: Drag,
        over_composer: bool,
        can_accept: bool,
        external: Vec<Dropped<T>>,
        internal: Option<T>,
    ) -> Intake<T> {
        if !drag.recognized(over_composer) {
            return Intake::Ignore;
        }
        self.reset_drag();
        if !can_accept {
            return Intake::Handled(Vec::new());
        }
        let files = if drag == Drag::InternalImage {
            internal.map_or(external, |item| {
                vec![Dropped {
                    item,
                    directory: false,
                }]
            })
        } else {
            external
        };
        Intake::Handled(files)
    }

    pub fn open_preview(&mut self, id: String) {
        self.preview = Some(id);
    }
    pub fn close_preview(&mut self) {
        self.preview = None;
    }
    pub fn preview(&self) -> Option<&str> {
        self.preview.as_deref()
    }
    pub fn reconcile_preview<'a>(&mut self, ids: impl IntoIterator<Item = &'a str>) {
        if let Some(current) = self.preview()
            && !ids.into_iter().any(|id| id == current)
        {
            self.close_preview();
        }
    }
}

/// Horizontal overflow affordances, with the browser's 1px fractional-edge slack.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RailEdges {
    pub left: bool,
    pub right: bool,
}

pub fn rail_edges(scroll_left: f32, scroll_width: f32, client_width: f32) -> RailEdges {
    RailEdges {
        left: scroll_left > 1.,
        right: scroll_left < scroll_width - client_width - 1.,
    }
}

/// One viewport minus a card, floored so narrow rails still page usefully.
pub fn rail_page_distance(client_width: f32) -> f32 {
    (client_width - 64.).max(200.)
}

/// Coarse file-card presentation categories from `FileTypeIcon`. Detailed
/// language-specific code glyphs collapse to `Code` in this native port because
/// GPUI's monochrome SVG pipeline cannot reproduce their multicolor artwork.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileType {
    Code,
    Excel,
    Html,
    Image,
    Markdown,
    Other,
    Pdf,
    Ppt,
    Video,
    Word,
}

const CODE_FILE_NAMES: &[&str] = &[
    ".bash_profile",
    ".bashrc",
    ".env",
    ".gitattributes",
    ".gitconfig",
    ".gitignore",
    ".gitmodules",
    ".mailmap",
    ".profile",
    ".zprofile",
    ".zshrc",
    "bsdmakefile",
    "cmakelists.txt",
    "commit_editmsg",
    "compose.yaml",
    "compose.yml",
    "docker-compose.yaml",
    "docker-compose.yml",
    "dockerfile",
    "gemfile",
    "gnumakefile",
    "guardfile",
    "makefile",
    "npm-shrinkwrap.json",
    "package-lock.json",
    "package.json",
    "podfile",
    "rakefile",
];
const CODE_FILE_PREFIXES: &[&str] = &["dockerfile.", ".env."];
const CODE_FILE_SUFFIXES: &[&str] = &[
    ".component.ts",
    ".component.html",
    ".directive.ts",
    ".service.ts",
    ".module.ts",
    ".pipe.ts",
    ".guard.ts",
    ".interceptor.ts",
    ".dockerfile",
];
const CODE_EXTENSIONS: &[&str] = &[
    "bash", "c", "c++", "cc", "cfg", "cjs", "clj", "cljc", "cljs", "cmake", "cpp", "cs", "csh",
    "css", "csx", "cts", "cxx", "dart", "dtd", "edn", "env", "erl", "es6", "escript", "ex", "exs",
    "fish", "gemspec", "go", "gql", "graphql", "h", "h++", "hh", "hpp", "hrl", "hs", "hxx", "ini",
    "ipp", "java", "js", "json", "json5", "jsonc", "jsx", "ksh", "kt", "kts", "lhs", "lua", "m",
    "mak", "mjs", "mk", "mm", "mts", "node", "pch", "php", "php3", "php4", "php5", "phps", "phtml",
    "pl", "plist", "pm", "pod", "proto", "ps1", "psd1", "psm1", "py", "pyi", "pyw", "pyx", "r",
    "rake", "rb", "rmd", "rs", "sc", "scala", "sh", "sol", "sql", "svelte", "swift", "t", "tcsh",
    "toml", "tpp", "ts", "tsx", "vue", "wasm", "wast", "wat", "xml", "xsd", "xsl", "xslt", "yaml",
    "yml", "zig", "zsh",
];
const TRADITIONAL_NAME_TYPES: &[(&str, FileType)] = &[
    ("changelog", FileType::Markdown),
    ("contributing", FileType::Markdown),
    ("readme", FileType::Markdown),
];
const TRADITIONAL_EXTENSION_TYPES: &[(&str, FileType)] = &[
    ("scss", FileType::Code),
    ("sass", FileType::Code),
    ("less", FileType::Code),
    ("vue", FileType::Code),
    ("svelte", FileType::Code),
    ("astro", FileType::Code),
    ("bat", FileType::Code),
    ("cmd", FileType::Code),
    ("csv", FileType::Excel),
    ("tsv", FileType::Excel),
    ("html", FileType::Html),
    ("htm", FileType::Html),
    ("png", FileType::Image),
    ("jpg", FileType::Image),
    ("jpeg", FileType::Image),
    ("gif", FileType::Image),
    ("svg", FileType::Image),
    ("webp", FileType::Image),
    ("avif", FileType::Image),
    ("bmp", FileType::Image),
    ("ico", FileType::Image),
    ("tif", FileType::Image),
    ("tiff", FileType::Image),
    ("heic", FileType::Image),
    ("heif", FileType::Image),
    ("md", FileType::Markdown),
    ("mdx", FileType::Markdown),
    ("markdown", FileType::Markdown),
    ("pdf", FileType::Pdf),
    ("ppt", FileType::Ppt),
    ("pptx", FileType::Ppt),
    ("key", FileType::Ppt),
    ("mp4", FileType::Video),
    ("mov", FileType::Video),
    ("m4v", FileType::Video),
    ("webm", FileType::Video),
    ("mkv", FileType::Video),
    ("avi", FileType::Video),
    ("mpg", FileType::Video),
    ("mpeg", FileType::Video),
    ("doc", FileType::Word),
    ("docx", FileType::Word),
    ("rtf", FileType::Word),
    ("odt", FileType::Word),
    ("pages", FileType::Word),
    ("xls", FileType::Excel),
    ("xlsx", FileType::Excel),
    ("xlsm", FileType::Excel),
    ("xlsb", FileType::Excel),
    ("xlt", FileType::Excel),
    ("xltx", FileType::Excel),
    ("xltm", FileType::Excel),
    ("ods", FileType::Excel),
    ("ots", FileType::Excel),
    ("fods", FileType::Excel),
    ("numbers", FileType::Excel),
];

/// Basename using either browser-visible path separator.
pub fn file_basename(path: &str) -> &str {
    let slash = path.rfind('/').map(|index| index + 1).unwrap_or(0);
    let backslash = path.rfind('\\').map(|index| index + 1).unwrap_or(0);
    &path[slash.max(backslash)..]
}

/// Classify a path exactly to the coarse category owned by the file-card glyph:
/// lowercase matching, detailed code filename rules before traditional names,
/// then code/traditional extensions, then `other`.
pub fn classify_file_type(path: &str) -> FileType {
    let name = file_basename(path).to_lowercase();
    let extension = file_extension(&name).to_lowercase();
    if CODE_FILE_NAMES.contains(&name.as_str())
        || CODE_FILE_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix))
        || CODE_FILE_SUFFIXES
            .iter()
            .any(|suffix| name.ends_with(suffix))
        || CODE_EXTENSIONS.contains(&extension.as_str())
    {
        return FileType::Code;
    }
    if let Some((_, kind)) = TRADITIONAL_NAME_TYPES.iter().find(|(row, _)| *row == name) {
        return *kind;
    }
    TRADITIONAL_EXTENSION_TYPES
        .iter()
        .find(|(row, _)| *row == extension)
        .map(|(_, kind)| *kind)
        .unwrap_or(FileType::Other)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollBehavior {
    Auto,
    Smooth,
}

/// `pageBehavior()` from the DOM component: reduced motion disables smooth paging.
pub fn page_behavior(reduced_motion: bool) -> ScrollBehavior {
    if reduced_motion {
        ScrollBehavior::Auto
    } else {
        ScrollBehavior::Smooth
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WheelDeltaMode {
    Pixel,
    Line,
    Page,
}

pub const WHEEL_LINE_PX: f32 = 16.;
pub const WHEEL_TICK_CLAMP_PX: f32 = 60.;

/// Convert the DOM wheel rule into horizontal rail travel.
///
/// Any tick with a vertical component is consumed. A diagonal pan keeps its
/// horizontal delta; otherwise vertical travel is normalized and clamped per tick.
/// Purely horizontal or zero-delta wheel events return `None` and remain native.
pub fn rail_wheel_step(
    delta_x: f32,
    delta_y: f32,
    mode: WheelDeltaMode,
    client_width: f32,
) -> Option<f32> {
    if delta_y == 0. {
        return None;
    }
    let scale = match mode {
        WheelDeltaMode::Pixel => 1.,
        WheelDeltaMode::Line => WHEEL_LINE_PX,
        WheelDeltaMode::Page => client_width,
    };
    Some(if delta_x != 0. {
        delta_x * scale
    } else {
        delta_y.signum() * (delta_y.abs() * scale).min(WHEEL_TICK_CLAMP_PX)
    })
}

/// Extract the final suffix without changing case, using either path separator.
pub fn file_extension(path: &str) -> &str {
    let start = path.rfind(['/', '\\']).map_or(0, |separator| separator + 1);
    let name = &path[start..];
    name.rfind('.').map_or("", |dot| &name[dot + 1..])
}

/// Compact byte text matching `fileSizeText` (`312B`, `4.2KB`, `1.5MB`, `2.4GB`).
pub fn file_size_text(bytes: f64) -> String {
    if bytes < 1024. {
        return format!("{}B", trim_number(bytes));
    }
    let kb = bytes / 1024.;
    if kb < 1024. {
        return format!("{}KB", compact_unit(kb));
    }
    let mb = kb / 1024.;
    if mb < 1024. {
        return format!("{}MB", compact_unit(mb));
    }
    format!("{}GB", compact_unit(mb / 1024.))
}

fn compact_unit(value: f64) -> String {
    if value < 10. {
        // JavaScript `toFixed(1)` rounds decimal ties away from zero for the
        // exactly representable cases used by byte sizes, unlike Rust formatting.
        let rounded = ((value + f64::EPSILON) * 10.).round() / 10.;
        format!("{rounded:.1}")
    } else {
        value.round().to_string()
    }
}

fn trim_number(value: f64) -> String {
    if value.fract() == 0. {
        format!("{}", value as i64)
    } else {
        format!("{value:.1}")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileCardState {
    Uploading,
    Ready,
    Error,
}

/// The status/extension line rendered by a pending-file card.
pub fn file_card_meta(locale: Locale, name: &str, bytes: f64, state: FileCardState) -> String {
    match state {
        FileCardState::Uploading => message(locale, "file.uploading").to_owned(),
        FileCardState::Error => message(locale, "file.uploadFailed").to_owned(),
        FileCardState::Ready => {
            let extension = file_extension(name).to_uppercase();
            let extension = extension.chars().take(8).collect::<String>();
            let size = file_size_text(bytes);
            match (extension.is_empty(), size.is_empty()) {
                (false, false) => format!("{extension} {size}"),
                (false, true) => extension,
                (true, false) => size,
                (true, true) => String::new(),
            }
        }
    }
}

/// Loads a Gateway-authorized durable image URL and may expose a cached URL synchronously.
///
/// This is the native form of the React `ImageLoader` function-plus-optional-peek
/// contract. Loading stays single-threaded/UI-local; callers decide which executor
/// drives the returned future and settle it into [`MessageImageModel`].
pub trait ImageLoader {
    fn peek(&self, _attachment: &ImageAttachmentRef) -> Option<String> {
        None
    }

    fn load(
        &self,
        attachment: ImageAttachmentRef,
    ) -> LocalBoxFuture<'static, Result<String, anyhow::Error>>;
}

/// Display box computed for a lone history image.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SingleFit {
    pub width: u32,
    pub height: u32,
    pub object_position: ObjectPosition,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectPosition {
    CenterTop,
    LeftCenter,
    Center,
}

/// DeepSeek Chat's lone-image rule: long edge 240px, aspect ratio clamped to
/// `[0.25, 4]`, and never upscaled past the natural dimensions.
pub fn single_fit(width: u32, height: u32) -> SingleFit {
    let width = width.max(1) as f32;
    let height = height.max(1) as f32;
    let natural = width / height;
    let ratio = natural.clamp(0.25, 4.);
    let (box_width, box_height) = if ratio >= 1. {
        (240., 240. / ratio)
    } else {
        (240. * ratio, 240.)
    };
    let scale = (width / box_width).min(height / box_height).min(1.);
    SingleFit {
        width: ((box_width * scale).round() as u32).max(1),
        height: ((box_height * scale).round() as u32).max(1),
        object_position: if natural < 0.25 {
            ObjectPosition::CenterTop
        } else if natural > 4. {
            ObjectPosition::LeftCenter
        } else {
            ObjectPosition::Center
        },
    }
}

/// Durable image metadata carried by the attachment domain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageAttachmentRef {
    pub attachment_id: String,
    pub media_type: String,
    pub bytes: u64,
    pub width: u32,
    pub height: u32,
    pub name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImagePreview {
    pub url: String,
    pub name: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

/// One gallery entry: a durable admitted reference, or a submission echo's local preview.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MessageImageSpec {
    Attachment {
        attachment: ImageAttachmentRef,
        label: Option<String>,
    },
    Preview(ImagePreview),
}

/// Stable React key rule shared by native projection and gallery state reconciliation.
pub fn message_image_key(spec: &MessageImageSpec, index: usize) -> String {
    let key = match spec {
        MessageImageSpec::Attachment { attachment, .. } => attachment.attachment_id.as_str(),
        MessageImageSpec::Preview(preview) => preview.url.as_str(),
    };
    format!("{key}:{index}")
}

impl MessageImageSpec {
    pub fn dimensions(&self) -> Option<(u32, u32)> {
        match self {
            Self::Attachment { attachment, .. } => Some((attachment.width, attachment.height)),
            Self::Preview(preview) => Some((preview.width?, preview.height?)),
        }
    }

    pub fn label<'a>(&'a self, fallback: &'a str) -> &'a str {
        match self {
            Self::Attachment { attachment, label } => label
                .as_deref()
                .or(attachment.name.as_deref())
                .unwrap_or(fallback),
            Self::Preview(preview) => preview.name.as_deref().unwrap_or(fallback),
        }
    }

    pub fn file_name<'a>(&'a self) -> Option<&'a str> {
        match self {
            Self::Attachment { attachment, .. } => attachment.name.as_deref(),
            Self::Preview(preview) => preview.name.as_deref(),
        }
    }

    fn preview_url(&self) -> Option<&str> {
        match self {
            Self::Preview(preview) => Some(&preview.url),
            Self::Attachment { .. } => None,
        }
    }

    fn durable_media_type(&self) -> Option<&str> {
        match self {
            Self::Attachment { attachment, .. } => Some(&attachment.media_type),
            Self::Preview(_) => None,
        }
    }
}

/// Context-menu payload exposed for a loaded thumbnail and its lightbox original.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageMenuTarget {
    pub url: String,
    pub name: String,
    pub media_type: Option<String>,
}

/// Retryable per-image loading/open state with the same reset and stale-settlement
/// rules as the React effect in `MessageImage`.
#[derive(Clone, Debug)]
pub struct MessageImageModel {
    spec: MessageImageSpec,
    fallback_label: String,
    loaded: Option<String>,
    error: bool,
    open: bool,
    attempt: usize,
    request_generation: u64,
}

impl MessageImageModel {
    pub fn new(
        spec: MessageImageSpec,
        fallback_label: impl Into<String>,
        peek: Option<String>,
    ) -> Self {
        Self {
            spec,
            fallback_label: fallback_label.into(),
            loaded: peek,
            error: false,
            open: false,
            attempt: 0,
            request_generation: 0,
        }
    }

    /// Arm one load effect. Every first load and retry resets error state and
    /// synchronously reinstalls the cached peek (or clears it) before the async load.
    pub fn start_load(&mut self, peek: Option<String>) -> Option<u64> {
        if self.spec.preview_url().is_some() {
            return None;
        }
        self.error = false;
        self.loaded = peek;
        self.request_generation += 1;
        Some(self.request_generation)
    }

    /// Retry re-arms the same effect path; it is not a separate loading branch.
    pub fn retry(&mut self, peek: Option<String>) -> Option<u64> {
        self.attempt += 1;
        self.start_load(peek)
    }

    /// Settle a request. Stale generations are ignored exactly like the React
    /// effect's liveness flag after replacement or unmount.
    pub fn settle_load(&mut self, generation: u64, result: Result<String, String>) -> bool {
        if generation != self.request_generation || self.spec.preview_url().is_some() {
            return false;
        }
        match result {
            Ok(url) => {
                self.loaded = Some(url);
                self.error = false;
            }
            Err(_) => {
                self.error = true;
            }
        }
        true
    }

    pub fn source(&self) -> Option<&str> {
        self.spec.preview_url().or(self.loaded.as_deref())
    }

    pub fn label(&self) -> &str {
        self.spec.label(&self.fallback_label)
    }

    pub fn error(&self) -> bool {
        self.error
    }

    pub fn open(&self) -> bool {
        self.open
    }

    pub fn attempt(&self) -> usize {
        self.attempt
    }

    pub fn load_started(&self) -> bool {
        self.request_generation != 0
    }

    /// A click opens only after a source exists; loading clicks are ignored.
    pub fn click(&mut self) -> bool {
        if self.source().is_some() && !self.error {
            self.open = true;
            true
        } else {
            false
        }
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    pub fn menu_target(&self) -> Option<ImageMenuTarget> {
        let url = self.source()?.to_owned();
        Some(ImageMenuTarget {
            url,
            name: self.label().to_owned(),
            media_type: self.spec.durable_media_type().map(str::to_owned),
        })
    }

    pub fn set_fallback_label(&mut self, label: impl Into<String>) {
        self.fallback_label = label.into();
    }

    pub fn spec(&self) -> &MessageImageSpec {
        &self.spec
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageVariant {
    Single,
    Tile,
    Thumbnail,
}

/// Gallery variant selection from `ImageGallery`.
pub fn image_variant(count: usize, compact: bool, thumbnail: bool) -> Option<ImageVariant> {
    if count == 0 {
        None
    } else if thumbnail {
        Some(ImageVariant::Thumbnail)
    } else if compact || count > 1 {
        Some(ImageVariant::Tile)
    } else {
        Some(ImageVariant::Single)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LightboxLabels {
    pub dialog: String,
    pub close: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageImageLabels {
    pub image: String,
    pub open: String,
    pub open_named_template: String,
    pub loading: String,
    pub load_failed: String,
    pub lightbox: LightboxLabels,
}

impl MessageImageLabels {
    pub fn open_named(&self, label: &str) -> String {
        self.open_named_template.replace("{label}", label)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttachmentRailLabels {
    pub group: String,
    pub scroll_left: String,
    pub scroll_right: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DropOverlayLabels {
    pub title: String,
    pub desc: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileCardLabels {
    pub label: String,
    pub remove: String,
    pub uploading: String,
    pub failed: String,
    pub retry: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DropLimits {
    pub count: usize,
    pub size: String,
}

fn interpolate(template: &str, name: &str, value: &str) -> String {
    template.replace(&format!("{{{name}}}"), value)
}

pub fn lightbox_labels(locale: Locale) -> LightboxLabels {
    LightboxLabels {
        dialog: message(locale, "image.preview").to_owned(),
        close: message(locale, "image.closePreview").to_owned(),
    }
}

pub fn message_image_labels(locale: Locale) -> MessageImageLabels {
    MessageImageLabels {
        image: message(locale, "image.label").to_owned(),
        open: message(locale, "image.openOriginal").to_owned(),
        open_named_template: message(locale, "image.openOriginalLabel").to_owned(),
        loading: message(locale, "image.loading").to_owned(),
        load_failed: message(locale, "image.loadFailed").to_owned(),
        lightbox: lightbox_labels(locale),
    }
}

pub fn drop_overlay_labels(
    locale: Locale,
    accepting: bool,
    limits: Option<&DropLimits>,
) -> DropOverlayLabels {
    if !accepting {
        return DropOverlayLabels {
            title: message(locale, "attachment.dropBlocked").to_owned(),
            desc: None,
        };
    }
    DropOverlayLabels {
        title: message(locale, "attachment.dropTitle").to_owned(),
        desc: limits.map(|limits| {
            interpolate(
                &interpolate(
                    message(locale, "attachment.dropDesc"),
                    "count",
                    &limits.count.to_string(),
                ),
                "size",
                &limits.size,
            )
        }),
    }
}

pub fn file_card_labels(locale: Locale, name: &str) -> FileCardLabels {
    FileCardLabels {
        label: message(locale, "file.pending").to_owned(),
        remove: interpolate(message(locale, "file.remove"), "name", name),
        uploading: message(locale, "file.uploading").to_owned(),
        failed: message(locale, "file.uploadFailed").to_owned(),
        retry: interpolate(message(locale, "file.retry"), "name", name),
    }
}

pub fn attachment_rail_labels(locale: Locale) -> AttachmentRailLabels {
    AttachmentRailLabels {
        group: message(locale, "attachment.pending").to_owned(),
        scroll_left: message(locale, "attachment.scrollLeft").to_owned(),
        scroll_right: message(locale, "attachment.scrollRight").to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_external_drags_keep_the_overlay_and_preserve_directory_metadata() {
        let mut surface = Surface::default();
        surface.enter(Drag::ExternalFiles, false);
        surface.enter(Drag::ExternalFiles, true);
        surface.leave(Drag::ExternalFiles, true, false);
        assert!(surface.overlay());
        let directory = Dropped {
            item: "folder",
            directory: true,
        };
        assert_eq!(
            surface.intake(
                Drag::ExternalFiles,
                true,
                true,
                vec![Dropped {
                    item: "folder",
                    directory: true
                }],
                None
            ),
            Intake::Handled(vec![directory])
        );
        assert!(!surface.overlay());
    }

    #[test]
    fn an_internal_image_only_drops_at_the_composer_and_removed_previews_close() {
        let mut surface = Surface::default();
        assert!(!surface.enter(Drag::InternalImage, false));
        assert_eq!(
            surface.intake(Drag::InternalImage, false, true, vec![], Some("image")),
            Intake::Ignore
        );
        surface.enter(Drag::InternalImage, true);
        assert!(!surface.overlay());
        assert_eq!(
            surface.intake(Drag::InternalImage, true, true, vec![], Some("image")),
            Intake::Handled(vec![Dropped {
                item: "image",
                directory: false
            }])
        );
        surface.open_preview("image".into());
        surface.reconcile_preview(["other"]);
        assert_eq!(surface.preview(), None);
    }

    #[test]
    fn transfer_item_pairs_only_file_entries_with_file_indices() {
        let directories = dropped_directory_indices(
            &[
                TransferItem {
                    file: true,
                    directory: Some(true),
                },
                TransferItem {
                    file: false,
                    directory: None,
                },
                TransferItem {
                    file: true,
                    directory: Some(false),
                },
                TransferItem {
                    file: true,
                    directory: None,
                },
            ],
            3,
        );
        assert_eq!(directories, BTreeSet::from([0]));
    }

    #[test]
    fn rail_geometry_and_wheel_conversion_match_the_dom_rules() {
        assert_eq!(
            rail_edges(0., 400., 200.),
            RailEdges {
                left: false,
                right: true
            }
        );
        assert_eq!(rail_edges(0., 200., 200.), RailEdges::default());
        assert_eq!(
            rail_edges(100., 400., 200.),
            RailEdges {
                left: true,
                right: true
            }
        );
        assert_eq!(rail_page_distance(200.), 200.);
        assert_eq!(rail_page_distance(400.), 336.);
        assert_eq!(
            rail_wheel_step(0., 30., WheelDeltaMode::Pixel, 200.),
            Some(30.)
        );
        assert_eq!(
            rail_wheel_step(0., 500., WheelDeltaMode::Pixel, 200.),
            Some(60.)
        );
        assert_eq!(
            rail_wheel_step(0., 2., WheelDeltaMode::Line, 200.),
            Some(32.)
        );
        assert_eq!(
            rail_wheel_step(0., -1., WheelDeltaMode::Page, 200.),
            Some(-60.)
        );
        assert_eq!(
            rail_wheel_step(12., 30., WheelDeltaMode::Pixel, 200.),
            Some(12.)
        );
        assert_eq!(rail_wheel_step(12., 0., WheelDeltaMode::Pixel, 200.), None);
    }

    #[test]
    fn file_card_formatting_matches_the_shared_primitive_rules() {
        assert_eq!(file_extension("/tmp/Report.PDF"), "PDF");
        assert_eq!(file_extension("C:\\docs\\archive.tar.gz"), "gz");
        assert_eq!(file_extension("Makefile"), "");
        assert_eq!(file_size_text(312.), "312B");
        assert_eq!(file_size_text(4.25 * 1024.), "4.3KB");
        assert_eq!(file_size_text(1024.), "1.0KB");
        assert_eq!(file_size_text(1.5 * 1024. * 1024.), "1.5MB");
        assert_eq!(
            file_card_meta(Locale::En, "report.pdf", 3., FileCardState::Ready),
            "PDF 3B"
        );
        assert_eq!(
            file_card_meta(Locale::En, "report.pdf", 3., FileCardState::Uploading),
            "Uploading…"
        );
    }

    #[test]
    fn lone_image_fit_clamps_ratio_and_never_upscales() {
        let fit = single_fit(640, 320);
        assert_eq!(fit.width, 240);
        assert_eq!(fit.height, 120);
        assert_eq!(fit.object_position, ObjectPosition::Center);
        let tall = single_fit(100, 2000);
        assert_eq!((tall.width, tall.height), (60, 240));
        assert_eq!(tall.object_position, ObjectPosition::CenterTop);
        let wide = single_fit(4000, 100);
        assert_eq!((wide.width, wide.height), (240, 60));
        assert_eq!(wide.object_position, ObjectPosition::LeftCenter);
        let small = single_fit(100, 100);
        assert_eq!((small.width, small.height), (100, 100));
    }

    #[test]
    fn message_image_model_resets_retries_and_ignores_stale_settlement() {
        let attachment = ImageAttachmentRef {
            attachment_id:
                "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
            media_type: "image/png".into(),
            bytes: 68,
            width: 640,
            height: 320,
            name: Some("history.png".into()),
        };
        let spec = MessageImageSpec::Attachment {
            attachment,
            label: None,
        };
        let mut model = MessageImageModel::new(spec, "Image", Some("blob:seeded".into()));
        assert_eq!(model.source(), Some("blob:seeded"));
        let first = model.start_load(None).unwrap();
        assert_eq!(model.source(), None);
        assert!(!model.click());
        assert!(model.settle_load(first, Err("offline".into())));
        assert!(model.error());
        let stale = first;
        let retry = model.retry(Some("blob:seeded".into())).unwrap();
        assert_eq!(model.attempt(), 1);
        assert!(!model.error());
        assert_eq!(model.source(), Some("blob:seeded"));
        assert!(!model.settle_load(stale, Ok("blob:stale".into())));
        assert!(model.settle_load(retry, Ok("blob:retry".into())));
        assert_eq!(model.source(), Some("blob:retry"));
        assert!(model.click());
        assert!(model.open());
        assert_eq!(
            model.menu_target(),
            Some(ImageMenuTarget {
                url: "blob:retry".into(),
                name: "history.png".into(),
                media_type: Some("image/png".into()),
            })
        );
        model.close();
        assert!(!model.open());
    }

    #[test]
    fn preview_images_do_not_invoke_the_durable_loader() {
        let mut model = MessageImageModel::new(
            MessageImageSpec::Preview(ImagePreview {
                url: "blob:echo".into(),
                name: Some("echo.png".into()),
                width: Some(640),
                height: Some(320),
            }),
            "Image",
            None,
        );
        assert_eq!(model.start_load(None), None);
        assert_eq!(model.source(), Some("blob:echo"));
        assert!(model.click());
        assert!(model.open());
    }

    #[test]
    fn labels_and_gallery_variant_selection_match_the_plugin_contract() {
        let labels = message_image_labels(Locale::En);
        assert_eq!(
            labels.open_named("history.png"),
            "history.png, click to view original"
        );
        assert_eq!(image_variant(0, false, false), None);
        assert_eq!(image_variant(1, false, false), Some(ImageVariant::Single));
        assert_eq!(image_variant(2, false, false), Some(ImageVariant::Tile));
        assert_eq!(image_variant(1, true, false), Some(ImageVariant::Tile));
        assert_eq!(image_variant(1, false, true), Some(ImageVariant::Thumbnail));
        let overlay = drop_overlay_labels(
            Locale::En,
            true,
            Some(&DropLimits {
                count: 20,
                size: "5MB".into(),
            }),
        );
        assert_eq!(
            overlay.desc.as_deref(),
            Some("Image limit: up to 20 images, 5MB each")
        );
    }
    #[test]
    fn file_type_classification_and_drop_effect_match_the_transfer_contract() {
        assert_eq!(classify_file_type("src/main.rs"), FileType::Code);
        assert_eq!(classify_file_type("Dockerfile.web"), FileType::Code);
        assert_eq!(classify_file_type("README"), FileType::Markdown);
        assert_eq!(classify_file_type("book.xlsx"), FileType::Excel);
        assert_eq!(classify_file_type("scan.PDF"), FileType::Pdf);
        assert_eq!(classify_file_type("movie.mov"), FileType::Video);
        assert_eq!(classify_file_type("notes"), FileType::Other);
        assert_eq!(file_extension("a\\b/archive.tar.gz"), "gz");
        assert_eq!(drop_effect(true), DropEffect::Copy);
        assert_eq!(drop_effect(false), DropEffect::None);
        assert!(left_viewport(0., 20., 800., 600.));
        assert!(left_viewport(800., 20., 800., 600.));
        assert!(!left_viewport(20., 20., 800., 600.));
    }
}
