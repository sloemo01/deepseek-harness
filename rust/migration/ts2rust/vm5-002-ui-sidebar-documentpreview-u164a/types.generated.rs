// GENERATED MIGRATION SKELETON — complete exact behavior from IR.
#![allow(dead_code)]


// source: packages/client/ui-sidebar-documentpreview/src/client/PreviewFrame.tsx
pub type NavigatorSeatProps = Pick;


// source: packages/client/ui-sidebar-documentpreview/src/client/PreviewFrame.tsx
pub type PreviewFrameProps = NavigatorSeatPropsThePathTheHeaderShowsReadonlyPathStringContextMenuHandlersBoundToTheHeaderPathReadonlyPathTriggerContextMenuTriggerPropsANoticeAboveTheHeaderReadonlyBannerReactNodeControlsBetweenThePathAndTheFileHandoffReadonlyToolsReactNodeTheContributionsThatHandTheFileToTheHostInTheSamePositionInEveryStateBeforeTheNavigatorToggleReadonlyHandoffReactNodeTheContentBeforeTheNavigatorReadonlyChildrenReactNodeDataAttributesForwardedToTheRootElementReadonlyAttributeDataStringStringUndefined;


// source: packages/client/ui-sidebar-documentpreview/src/client/TextPreview.tsx
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct TextPreviewInjected {
    pub hooks: serde_json::Value,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/TextPreview.tsx
pub type TextPreviewProps = PropsRuntime;


// source: packages/client/ui-sidebar-documentpreview/src/client/code/CodeBody.tsx
pub type CodeBodyProps = DocumentPreviewPropsPropsLocale;


// source: packages/client/ui-sidebar-documentpreview/src/client/document/contract.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct DocumentTextPage {
    pub offset: f64,
    pub text: String,
    pub lines: f64,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/document/contract.ts
pub type DocumentContent = ReadonlyKindTextReadonlyTextStringReadonlyPagesReadonlyDocumentTextPageReadonlyEofBooleanReadonlyKindBytesReadonlyDataUint8Array;


// source: packages/client/ui-sidebar-documentpreview/src/client/document/contract.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct DocumentBodyOwner {
    #[serde(rename = "addResource")]
    pub add_resource: AddressStringVoid,
    #[serde(rename = "setResources")]
    pub set_resources: AddressesReadonlyStringVoid,
    #[serde(rename = "resourceAddress")]
    pub resource_address: String,
    pub content: DocumentContent,
    pub wrap: bool,
    #[serde(rename = "scrollportRef")]
    pub scrollport_ref: RefCallback,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/document/contract.ts
pub type DocumentPreviewProps = PropsRuntime;


// source: packages/client/ui-sidebar-documentpreview/src/client/document/registry.ts
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub enum DocumentLoadMode {
    #[serde(rename = "text-pages")]
    TextPages,
    #[serde(rename = "bytes-complete")]
    BytesComplete,
    #[serde(rename = "renderer")]
    Renderer,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/document/registry.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct DocumentPreviewDefinition {
    pub id: String,
    pub extensions: Vec<String>,
    #[serde(rename = "binaryExtensions")]
    pub binary_extensions: Option<Vec<String>>,
    pub priority: Option<String>,
    pub title: String,
    pub loading: DocumentLoadMode,
    pub wrap: Option<bool>,
    #[serde(rename = "sourceLines")]
    pub source_lines: Option<bool>,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/excel/LazyExcelBody.tsx
pub type ExcelBodyProps = DocumentPreviewPropsPropsLocale;


// source: packages/client/ui-sidebar-documentpreview/src/client/excel/LazyExcelBody.tsx
pub type LoadedExcelBodyProps = ExcelBodyPropsReadonlyFormatExcelFormatReadonlyLoadingReactNode;


// source: packages/client/ui-sidebar-documentpreview/src/client/excel/excel.tsx
pub type State = serde_json::Value;


// source: packages/client/ui-sidebar-documentpreview/src/client/excel/format.ts
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub enum ExcelFormat {
    #[serde(rename = "xlsx")]
    Xlsx,
    #[serde(rename = "xls")]
    Xls,
    #[serde(rename = "csv")]
    Csv,
    #[serde(rename = "tsv")]
    Tsv,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/excel/locales.ts
pub type ExcelPreviewKey = KeyofTypeofZh;


// source: packages/client/ui-sidebar-documentpreview/src/client/excel/model.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ExcelLimits {
    #[serde(rename = "maxBytes")]
    pub max_bytes: f64,
    #[serde(rename = "maxCells")]
    pub max_cells: f64,
    #[serde(rename = "timeoutMs")]
    pub timeout_ms: f64,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/excel/model.ts
pub type ExcelUnsupportedFeature = TypeofEXCELUNSUPPORTEDFEATURESNumber;


// source: packages/client/ui-sidebar-documentpreview/src/client/excel/model.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ExcelPreview {
    pub sheets: Vec<Sheet>,
    #[serde(rename = "missingResults")]
    pub missing_results: f64,
    #[serde(rename = "unsupportedFeatures")]
    pub unsupported_features: Vec<ExcelUnsupportedFeature>,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/excel/xlsx.ts
pub type RichTextRun = serde_json::Value;


// source: packages/client/ui-sidebar-documentpreview/src/client/face.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct TextInjected {
    #[serde(rename = "addResource")]
    pub add_resource: TabIdTabIdAddressStringSignalAbortSignalVoid,
    #[serde(rename = "setResources")]
    pub set_resources: TabIdTabIdAddressesReadonlyStringSignalAbortSignalVoid,
    #[serde(rename = "loadPage")]
    pub load_page: TabIdTabIdFileSessionFileOffsetNumberSignalAbortSignalObservedVersionStringVoid,
    #[serde(rename = "reloadPages")]
    pub reload_pages: TabIdTabIdFileSessionFileSignalAbortSignalObservedVersionStringVoid,
    #[serde(rename = "loadAll")]
    pub load_all: TabIdTabIdFileSessionFileSignalAbortSignalObservedVersionStringVoid,
    #[serde(rename = "reloadAll")]
    pub reload_all: TabIdTabIdFileSessionFileSignalAbortSignalObservedVersionStringVoid,
    #[serde(rename = "prepareRenderer")]
    pub prepare_renderer: TabIdTabIdSignalAbortSignalRendererIdStringObservedVersionStringReloadBooleanVoid,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/face.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct TabReads {
    pub group: ResourceGroup,
    pub generation: f64,
    pub version: Option<String>,
    pub mode: DocumentLoadMode,
    #[serde(rename = "rendererId")]
    pub renderer_id: Option<String>,
    pub controller: Option<AbortController>,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/failure-line.ts
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub enum EmptyFailureRecourse {
    #[serde(rename = "open")]
    Open,
    #[serde(rename = "retry")]
    Retry,
    #[serde(rename = "none")]
    None,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/html/HtmlBody.tsx
pub type HtmlBodyProps = DocumentPreviewPropsPropsLocale;


// source: packages/client/ui-sidebar-documentpreview/src/client/html/HtmlBody.tsx
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct HtmlBodyInjected {
    pub hooks: serde_json::Value,
    #[serde(rename = "readRelated")]
    pub read_related: ReadHtmlRelated,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/html/HtmlBody.tsx
pub type FrameInput = Pick;


// source: packages/client/ui-sidebar-documentpreview/src/client/html/HtmlBody.tsx
pub type FrameState = Pick;


// source: packages/client/ui-sidebar-documentpreview/src/client/html/bootstrap.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct HtmlAsset {
    pub kind: String,
    pub reference: String,
    pub data: Uint8Array,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/html/bootstrap.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct HtmlBundle {
    pub data: Uint8Array,
    pub assets: Vec<HtmlAsset>,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/html/locales.ts
pub type HtmlPreviewKey = KeyofTypeofZh;


// source: packages/client/ui-sidebar-documentpreview/src/client/html/pack.ts
pub type ReadHtmlRelative = ReferenceStringSignalAbortSignalPromise;


// source: packages/client/ui-sidebar-documentpreview/src/client/html/read-relative.ts
pub type ReadHtmlRelated = AddressStringRelativePathStringSignalAbortSignalPromise;


// source: packages/client/ui-sidebar-documentpreview/src/client/image/ImageBody.tsx
pub type ImageMediaType = TypeofIMAGEMEDIATYPESKeyofTypeofIMAGEMEDIATYPES;


// source: packages/client/ui-sidebar-documentpreview/src/client/image/ImageBody.tsx
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ImageBodyInjected {
    #[serde(rename = "fileDrag")]
    pub file_drag: ImportDeepseekAiDshClientUiPrimitivesFileDragActions,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/image/ImageBody.tsx
pub type ImageBodyProps = DocumentPreviewPropsPropsLocale;


// source: packages/client/ui-sidebar-documentpreview/src/client/image/ImageBody.tsx
pub type ImageSource = ReadonlyKindReadyReadonlyDataUint8Array;


// source: packages/client/ui-sidebar-documentpreview/src/client/image/locales.ts
pub type ImagePreviewKey = KeyofTypeofZh;


// source: packages/client/ui-sidebar-documentpreview/src/client/locales.ts
pub type SidebarDocumentPreviewKey = KeyofTypeofZh;


// source: packages/client/ui-sidebar-documentpreview/src/client/markdown/MarkdownBody.tsx
pub type MarkdownBodyProps = DocumentPreviewPropsPropsLocale;


// source: packages/client/ui-sidebar-documentpreview/src/client/markdown/frontmatter-fields.tsx
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct FrontmatterField {
    pub key: String,
    pub value: String,
    pub block: bool,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/markdown/frontmatter-fields.tsx
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct FrontmatterFieldsProps {
    pub source: String,
    pub fallback: ReactNode,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/markdown/frontmatter.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct FrontmatterSplit {
    pub source: String,
    pub body: String,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/markdown/locales.ts
pub type MarkdownPreviewKey = KeyofTypeofZh;


// source: packages/client/ui-sidebar-documentpreview/src/client/office/FontNotice.tsx
pub type FontNoticeProps = PropsLocale;


// source: packages/client/ui-sidebar-documentpreview/src/client/office/OfficeBody.tsx
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct OfficeBodyInjected {
    #[serde(rename = "retainTab")]
    pub retain_tab: TabTabIdSignalAbortSignalVoid,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/office/OfficeBody.tsx
pub type OfficeBodyProps = DocumentPreviewPropsPropsStore;


// source: packages/client/ui-sidebar-documentpreview/src/client/office/OfficeFontAction.tsx
pub type OfficeFontActionProps = PropsRuntime;


// source: packages/client/ui-sidebar-documentpreview/src/client/office/cache.ts
pub type OfficeFileBytes = DocumentFileBytesReadonlyMissingFontsReadonlyStringReadonlyGenerationOfficeKitGeneration;


// source: packages/client/ui-sidebar-documentpreview/src/client/office/cache.ts
pub type ReadOfficeDocument = FileSessionFileSignalAbortSignalPromise;


// source: packages/client/ui-sidebar-documentpreview/src/client/office/cache.ts
pub type ReadOfficeBytes = FileSessionFileSignalAbortSignalPriorityOfficeKitPriorityReturnType;


// source: packages/client/ui-sidebar-documentpreview/src/client/office/cache.ts
pub type Result = Awaited;


// source: packages/client/ui-sidebar-documentpreview/src/client/office/cache.ts
pub type Success = Extract;


// source: packages/client/ui-sidebar-documentpreview/src/client/office/cache.ts
pub type Stat = FileSessionFileSignalAbortSignalPromise;


// source: packages/client/ui-sidebar-documentpreview/src/client/office/cache.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct Pending {
    pub controller: AbortController,
    pub promise: Result,
    pub users: f64,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/office/face.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct OfficeLoadInjected {
    pub load: TabIdTabIdRevisionNumberFileSessionFileSignalAbortSignalLoadedVersionStringVoidFailedVoidVoid,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/office/locales.ts
pub type OfficePreviewKey = KeyofTypeofZh;


// source: packages/client/ui-sidebar-documentpreview/src/client/office/store.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct OfficeView {
    pub revision: f64,
    pub file: Option<OfficeFileBytes>,
    pub failure: Option<serde_json::Value>,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/office/store.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct OfficeState {
    #[serde(rename = "byTab")]
    pub by_tab: Record,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/office/store.ts
pub type OfficeActions = serde_json::Value;


// source: packages/client/ui-sidebar-documentpreview/src/client/office/store.ts
pub type OfficeStore = ReturnType;


// source: packages/client/ui-sidebar-documentpreview/src/client/pdf/assets.ts
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub enum PdfAssetKind {
    #[serde(rename = "cMapUrl")]
    CMapUrl,
    #[serde(rename = "standardFontDataUrl")]
    StandardFontDataUrl,
    #[serde(rename = "wasmUrl")]
    WasmUrl,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/pdf/assets.ts
pub type PdfAssetMap = Readonly;


// source: packages/client/ui-sidebar-documentpreview/src/client/pdf/assets.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct PdfBinaryDataFactory {

}


// source: packages/client/ui-sidebar-documentpreview/src/client/pdf/document.ts
pub type PdfDocument = Pick;


// source: packages/client/ui-sidebar-documentpreview/src/client/pdf/document.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct PdfSession {
    pub document: PdfDocument,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/pdf/document.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct PdfPageSize {
    pub width: f64,
    pub height: f64,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/pdf/document.ts
pub type RenderPdfText = PagePDFPageProxyViewportPageViewportReadonlyPromisePromise;


// source: packages/client/ui-sidebar-documentpreview/src/client/pdf/locales.ts
pub type PdfLocaleKey = KeyofTypeofZh;


// source: packages/client/ui-sidebar-documentpreview/src/client/pdf/pdf.tsx
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct PdfBodyInjected {
    #[serde(rename = "retainTab")]
    pub retain_tab: TabIdTabIdSignalAbortSignalVoid,
    #[serde(rename = "ZoomViewport")]
    pub zoom_viewport: ComponentType,
    #[serde(rename = "zoomSurfaceClass")]
    pub zoom_surface_class: String,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/pdf/pdf.tsx
pub type PdfBodyProps = DocumentPreviewPropsPropsLocale;


// source: packages/client/ui-sidebar-documentpreview/src/client/pdf/pdf.tsx
pub type LoadState = ReadonlyKindLoadedReadonlyDataUint8Array;


// source: packages/client/ui-sidebar-documentpreview/src/client/pdf/store.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct PdfView {
    pub page: f64,
    pub zoom: Option<ZoomPreference>,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/pdf/store.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct PdfState {
    #[serde(rename = "byTab")]
    pub by_tab: Record,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/pdf/store.ts
pub type PdfActions = serde_json::Value;


// source: packages/client/ui-sidebar-documentpreview/src/client/pdf/store.ts
pub type PdfStore = ReturnType;


// source: packages/client/ui-sidebar-documentpreview/src/client/rpc.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct WorkspaceFilesReadRemote {
    #[serde(rename = "workspaceFiles")]
    pub workspace_files: serde_json::Value,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/rpc.ts
pub type ReadWorkspaceFilePage = SessionIdSessionIdPathStringOffsetNumberSignalAbortSignalPromise;


// source: packages/client/ui-sidebar-documentpreview/src/client/rpc.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct SessionFile {
    #[serde(rename = "sessionId")]
    pub session_id: SessionId,
    pub path: String,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/rpc.ts
pub type DocumentFileBytes = WorkspaceFileBytes;


// source: packages/client/ui-sidebar-documentpreview/src/client/rpc.ts
pub type ReadDocumentBytes = FileSessionFileSignalAbortSignalPromise;


// source: packages/client/ui-sidebar-documentpreview/src/client/store.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct TextPage {
    pub text: String,
    pub lines: f64,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/store.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct TextTabState {
    #[serde(rename = "autoRefresh")]
    pub auto_refresh: bool,
    #[serde(rename = "resourcesDirty")]
    pub resources_dirty: bool,
    #[serde(rename = "rendererId")]
    pub renderer_id: Option<String>,
    pub mode: Option<DocumentLoadMode>,
    #[serde(rename = "contentRendererId")]
    pub content_renderer_id: Option<String>,
    #[serde(rename = "loadRevision")]
    pub load_revision: f64,
    pub complete: Option<DocumentFileBytes>,
    pub version: Option<String>,
    #[serde(rename = "observedVersion")]
    pub observed_version: Option<String>,
    pub pages: Record,
    pub eof: bool,
    pub loading: bool,
    pub failure: Option<RemoteFailure>,
    #[serde(rename = "scrollTop")]
    pub scroll_top: f64,
    pub wrap: bool,
    pub revision: Option<f64>,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/store.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct TextState {
    #[serde(rename = "byTab")]
    pub by_tab: Record,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/store.ts
pub type TextActions = serde_json::Value;


// source: packages/client/ui-sidebar-documentpreview/src/client/store.ts
pub type TextStore = ReturnType;


// source: packages/client/ui-sidebar-documentpreview/src/client/text/lines.ts
pub type LoadedPage = DocumentTextPage;


// source: packages/client/ui-sidebar-documentpreview/src/client/zoom/ZoomViewport.tsx
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct PointerAnchor {
    pub surface: HTMLElement,
    pub x: f64,
    pub y: f64,
    #[serde(rename = "clientX")]
    pub client_x: f64,
    #[serde(rename = "clientY")]
    pub client_y: f64,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/zoom/ZoomViewport.tsx
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ZoomViewportProps {
    pub preference: ZoomPreference,
    #[serde(rename = "intrinsicWidth")]
    pub intrinsic_width: Option<f64>,
    #[serde(rename = "horizontalInset")]
    pub horizontal_inset: Option<f64>,
    pub labels: ZoomLabels,
    pub signal: AbortSignal,
    #[serde(rename = "scrollportRef")]
    pub scrollport_ref: RefCallback,
    #[serde(rename = "onPreference")]
    pub on_preference: PreferenceZoomPreferenceVoid,
    #[serde(rename = "onRenderZoom")]
    pub on_render_zoom: Option<ZoomNumberVoid>,
    pub children: ReactNode,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/zoom/locales.ts
pub type ZoomLocaleKey = KeyofTypeofZoomZh;


// source: packages/client/ui-sidebar-documentpreview/src/client/zoom/store.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ZoomInjected {
    #[serde(rename = "retainTab")]
    pub retain_tab: TabIdTabIdSignalAbortSignalVoid,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/zoom/store.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ZoomState {
    #[serde(rename = "byTab")]
    pub by_tab: Record,
}


// source: packages/client/ui-sidebar-documentpreview/src/client/zoom/store.ts
pub type ZoomActions = serde_json::Value;


// source: packages/client/ui-sidebar-documentpreview/src/client/zoom/store.ts
pub type ZoomStore = ReturnType;


// source: packages/client/ui-sidebar-documentpreview/src/client/zoom/types.ts
pub type ZoomPreference = ReadonlyKindFitWidthReadonlyKindFixedReadonlyScaleNumber;


// source: packages/client/ui-sidebar-documentpreview/src/client/zoom/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ZoomLabels {
    #[serde(rename = "fitWidth")]
    pub fit_width: String,
}


// source: packages/client/ui-sidebar-documentpreview/src/index.ts
pub type Config = DocumentPreviewConfig;


// source: packages/client/ui-sidebar-documentpreview/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct OfficeLimits {
    #[serde(rename = "maxCachedEntries")]
    pub max_cached_entries: f64,
    #[serde(rename = "maxCachedBytes")]
    pub max_cached_bytes: f64,
    #[serde(rename = "maxPending")]
    pub max_pending: f64,
    #[serde(rename = "maxReaders")]
    pub max_readers: f64,
}


// source: packages/client/ui-sidebar-documentpreview/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ExcelLimits {
    #[serde(rename = "maxBytes")]
    pub max_bytes: f64,
    #[serde(rename = "maxCells")]
    pub max_cells: f64,
    #[serde(rename = "timeoutMs")]
    pub timeout_ms: f64,
}


// source: packages/client/ui-sidebar-documentpreview/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct DocumentPreviewConfig {
    pub office: Volatile,
    pub excel: Volatile,
}
