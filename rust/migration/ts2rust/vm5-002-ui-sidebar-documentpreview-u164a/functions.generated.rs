// GENERATED MIGRATION SKELETON — complete exact behavior from IR.
#![allow(dead_code, unused_variables)]


// source: packages/client/ui-sidebar-documentpreview/src/client/LoadingIndicator.tsx
pub fn loading_indicator(label_inline_false: serde_json::Value) -> ReactNode {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/PreviewFrame.tsx
pub fn preview_frame(path_path_trigger_banner_tools_handoff_children_use_tab_info_render_factory_slot_data: PreviewFrameProps) -> ReactNode {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/SummaryPreview.tsx
pub fn summary_preview(use_tab_info_t: PropsRuntime) -> serde_json::Value {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/SummaryPreview.tsx
pub fn summary_title(t: PropsLocale) -> serde_json::Value {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/TextPreview.tsx
pub fn text_preview(use_tab_info_use_resource_use_store_actions_load_page_reload_pages_load_all_reload_all_prepare_renderer_use_document_previews_render_slot_render_factory_slot_t_add_resource_set_resources_use_context_menu_session_id: TextPreviewProps) -> ReactNode {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/TextTitle.tsx
pub fn text_title(use_tab_info: PropsRuntime) -> ReactNode {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/code/CodeBody.tsx
pub fn code_body(resource_address_content_wrap_scrollport_ref_t: CodeBodyProps) -> ReactNode {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/code/index.ts
pub fn apply(ctx: Context) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/definition.ts
pub fn basename_of(address: String) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/definition.ts
pub fn text_definition() -> SidebarRightTabDefinition {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/document/registry.ts
pub fn matching_document_previews(definitions: Vec<DocumentPreviewDefinition>, path: String) -> Vec<DocumentPreviewDefinition> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/document/registry.ts
pub fn binary_document_path(definitions: Vec<DocumentPreviewDefinition>, path: String) -> bool {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/document/suffix.ts
pub fn normalize_suffix(extension: String) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/document/suffix.ts
pub fn document_file_name(path: String) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/document/suffix.ts
pub fn matched_suffix_length(name: String, extensions: Vec<String>) -> f64 {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/document/tab-lifetime.ts
pub fn retain_document_tabs(ctx: Context) -> TabIdTabIdSignalAbortSignalForgetTabIdTabIdVoidVoid {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/document/unviewable.ts
pub fn unviewable_binary_path(path: String) -> bool {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/excel/LazyExcelBody.tsx
pub fn lazy_excel_body(props: ExcelBodyProps) -> ReactNode {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/excel/convert.ts
pub async fn convert_excel(bytes: Uint8Array, format: ExcelFormat, limits: ExcelLimits) -> ExcelPreview {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/excel/delimited.ts
pub fn convert_delimited(bytes: Uint8Array, format: String, limits: ExcelLimits) -> ExcelPreview {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/excel/excel.tsx
pub fn excel_body(content_format_limits_t_loading: LoadedExcelBodyProps) -> ReactNode {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/excel/format.ts
pub fn excel_format(path: String) -> ExcelFormat {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/excel/index.ts
pub fn apply(ctx: Context, limits: ExcelLimits) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/excel/model.ts
pub fn initial_selection(config: SheetConfig) -> NonNullable {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/excel/model.ts
pub fn format_cell(cell: Cell, number_format: String) -> Cell {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/excel/parse.ts
pub fn parse_excel(bytes: Uint8Array, format: ExcelFormat, limits: ExcelLimits, signal: AbortSignal) -> ExcelPreview {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/excel/parse.ts
pub fn valid_preview(value: serde_json::Value) -> ValueIsExcelPreview {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/excel/xls.ts
pub fn convert_xls(bytes: Uint8Array, limits: ExcelLimits) -> ExcelPreview {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/excel/xls.ts
pub fn map_xls_workbook(workbook: WorkBook, limits: ExcelLimits) -> ExcelPreview {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/excel/xlsx-archive.ts
pub fn part_key(path: String) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/excel/xlsx-archive.ts
pub fn decode_xml(bytes: Uint8Array) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/excel/xlsx-archive.ts
pub fn resolve_part(owner: String, target: String) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/excel/xlsx.ts
pub async fn convert_xlsx(bytes: Uint8Array, limits: ExcelLimits) -> ExcelPreview {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/excel/xlsx.ts
pub fn convert_cell(cell: Omit, colors: Vec<StringUndefined>) -> Cell {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/excel/xlsx.ts
pub fn rich_text_of(value: serde_json::Value) -> Option<Vec<RichTextRun>> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/excel/xlsx.ts
pub fn set_rich_text(result: Cell, runs: Vec<RichTextRun>, colors: Vec<StringUndefined>) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/excel/xlsx.ts
pub fn within_bounds(values: Record, length: f64) -> Record {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/excel/xlsx.ts
pub fn font_style(font: Option<Partial>, colors: Vec<StringUndefined>) -> CellStyle {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/excel/xlsx.ts
pub fn column_pixels(width: f64) -> f64 {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/excel/xlsx.ts
pub fn color_of(color: Option<Partial>, themes: Vec<StringUndefined>) -> Option<String> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/excel/xlsx.ts
pub fn theme_colors(workbook: ExcelJSWorkbook) -> Vec<StringUndefined> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/excel/xlsx.ts
pub fn record(value: serde_json::Value) -> std::collections::HashMap<String, serde_json::Value> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/face.ts
pub fn text_face(read: ReadWorkspaceFilePage, read_all: ReadDocumentBytes, resources: Resources) -> SessionIdSessionIdActionsBoundActions {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/failure-line.ts
pub fn human_bytes(bytes: f64) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/failure-line.ts
pub fn failure_line(t: TranslateNS, failure: RemoteFailure) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/failure-line.ts
pub fn empty_failure_recourse(failure: RemoteFailure) -> EmptyFailureRecourse {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/html/HtmlBody.tsx
pub fn html_frame(data_resource_address_read_related_add_resource_set_resources_signal_frame_name_t: FrameInputTHtmlBodyPropsT) -> ReactNode {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/html/HtmlBody.tsx
pub fn html_body(content_resource_address_read_related_use_tab_info_use_interactive_preview_add_resource_set_resources_t: HtmlBodyProps) -> ReactNode {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/html/HtmlBody.tsx
pub fn basic_html_frame(data_frame_name_t: Pick) -> ReactNode {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/html/basic-document.ts
pub fn create_basic_html_document(data: Uint8Array) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/html/bootstrap.ts
pub fn create_html_document(bundle: HtmlBundle) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/html/bytes.ts
pub fn decode_text(data: Uint8Array) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/html/bytes.ts
pub fn encode_text(text: String) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/html/index.ts
pub fn html_body_definition(title: String) -> DocumentPreviewDefinition {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/html/index.ts
pub fn apply(ctx: Context) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/html/pack.ts
pub fn relative(reference: String) -> bool {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/html/pack.ts
pub async fn pack_html(data: Uint8Array, read_relative: ReadHtmlRelative, signal: AbortSignal) -> HtmlBundle {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/html/read-relative.ts
pub fn create_read_html_relative(read_related: ReadHtmlRelated, address: String, lifetime: AbortSignal, add_resource: AddressStringVoid) -> ReadHtmlRelative {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/image/ImageBody.tsx
pub fn image_media_type(path: String) -> Option<ImageMediaType> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/image/ImageBody.tsx
pub fn image_body(props: ImageBodyProps) -> ReactNode {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/image/ImageBody.tsx
pub fn loaded_image(url_name_file_resource_address_preference_on_preference_labels_signal_scrollport_ref_t_file_drag_context_menu_props: serde_json::Value) -> ReactNode {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/image/index.ts
pub fn image_body_definition(title: String) -> DocumentPreviewDefinition {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/image/index.ts
pub fn apply(ctx: Context) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/image/pan.ts
pub fn bind_image_pan(image: HTMLImageElement) -> Void {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/index.ts
pub fn apply(ctx: ClientContext, config: SyncedConfig) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/markdown/MarkdownBody.tsx
pub fn frontmatter_fallback(fallback: FrontmatterFieldsProps) -> ReactNode {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/markdown/MarkdownBody.tsx
pub fn markdown_body(content_resource_address_use_resource_t: MarkdownBodyProps) -> ReactNode {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/markdown/MarkdownBody.tsx
pub fn frontmatter_box(source: serde_json::Value) -> ReactNode {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/markdown/frontmatter-fields.tsx
pub fn parse_fields(source: String) -> Option<Vec<FrontmatterField>> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/markdown/frontmatter-fields.tsx
pub fn node_text(source: String, node: serde_json::Value) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/markdown/frontmatter-fields.tsx
pub fn frontmatter_fields(source_fallback: FrontmatterFieldsProps) -> ReactNode {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/markdown/frontmatter.ts
pub fn split_frontmatter(text: String) -> Option<FrontmatterSplit> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/markdown/index.ts
pub fn markdown_definition(title: String) -> DocumentPreviewDefinition {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/markdown/index.ts
pub fn apply(ctx: Context) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/markdown/path-images.ts
pub fn markdown_image_url(base: String, document_path: Option<String>, destination: String) -> Option<String> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/office/FontNotice.tsx
pub fn font_notice(fonts_t: FontNoticeProps) -> ReactNode {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/office/OfficeBody.tsx
pub fn office_body(props: OfficeBodyProps) -> ReactNode {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/office/OfficeFontAction.tsx
pub fn office_font_action(content_use_tab_info_use_store_t: OfficeFontActionProps) -> ReactNode {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/office/face.ts
pub fn office_face(read: ReadOfficeDocument, describe_failure: FailureRemoteFailureReadonlyMessageStringString) -> SessionIdSessionIdActionsBoundActions {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/office/index.ts
pub fn apply(ctx: Context, config: OfficeLimits) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/office/index.ts
pub fn conversion_error_key(code: String) -> OfficePreviewKey {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/office/store.ts
pub fn create_office_store() -> EngineStoreHandle {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/pdf/LazyPdfBody.tsx
pub fn lazy_pdf_body(props: PdfBodyProps) -> ReactNode {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/pdf/assets.ts
pub fn create_pdf_binary_data_factory(assets: PdfAssetMap) -> NewPdfBinaryDataFactory {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/pdf/document.ts
pub async fn render_pdf_page(document: PdfDocument, page_number: f64, canvas: HTMLCanvasElement, signal: AbortSignal, pixel_ratio: f64, render_text: RenderPdfText) -> PdfPageSize {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/pdf/index.ts
pub fn pdf_body_definition(title: String) -> DocumentPreviewDefinition {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/pdf/index.ts
pub fn apply(ctx: Context) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/pdf/index.ts
pub fn pdf_body_registration(ctx: Context) -> serde_json::Value {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/pdf/pdf.tsx
pub fn pdf_body(props: PdfBodyPropsReadonlyLoadingReactNode) -> ReactNode {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/pdf/pdf.tsx
pub fn pdf_page(document_page_requested_initially_requested_on_visible_signal_on_width_zoom_zoom_surface_class_t: serde_json::Value) -> ReactNode {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/pdf/pdf.tsx
pub fn failure_text(error: serde_json::Value, t: PropsLocale) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/pdf/runtime.ts
pub fn open_pdf(data: Uint8Array, signal: AbortSignal, report_failure: ErrorPdfWorkerFailureVoid) -> PdfSession {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/pdf/store.ts
pub fn create_pdf_store() -> EngineStoreHandle {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/pdf/text.ts
pub fn pdf_text_renderer(host: HTMLDivElement) -> RenderPdfText {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/rpc.ts
pub fn host_file_of(address: String) -> SessionFile {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/rpc.ts
pub fn create_read_page(remote: WorkspaceFilesReadRemote) -> ReadWorkspaceFilePage {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/store.ts
pub fn fresh() -> TextTabState {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/store.ts
pub fn bucket(state: TextState, tab_id: TabId) -> TextTabState {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/store.ts
pub fn create_text_store() -> EngineStoreHandle {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/text/TextBody.tsx
pub fn text_body(content_use_tab_info: DocumentPreviewProps) -> ReactNode {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/text/index.ts
pub fn text_body_definition(title: String) -> DocumentPreviewDefinition {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/text/index.ts
pub fn apply(ctx: Context) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/text/lines.ts
pub fn lines_of(page: TextPage) -> Vec<String> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/text/lines.ts
pub fn loaded_pages(pages: Readonly) -> Vec<LoadedPage> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/text/lines.ts
pub fn last_line_loaded(pages: Vec<LoadedPage>) -> f64 {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/text/lines.ts
pub fn scroll_to_line(body: HTMLElement, line: f64) -> Option<HTMLElement> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/text/lines.ts
pub fn mark_line(body: HTMLElement, row: HTMLElement, line: f64) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/text/lines.ts
pub fn clear_line_mark(body: HTMLElement) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/zoom/ZoomViewport.tsx
pub fn pointer_anchor(client_x: f64, client_y: f64) -> Option<PointerAnchor> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/zoom/ZoomViewport.tsx
pub fn fit_width_zoom(viewport_width: f64, intrinsic_width: Option<f64>, horizontal_inset: serde_json::Value) -> f64 {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/zoom/ZoomViewport.tsx
pub fn zoom_viewport(props: ZoomViewportProps) -> ReactNode {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/client/zoom/store.ts
pub fn create_zoom_store() -> EngineStoreHandle {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/src/index.ts
pub fn apply(ctx: Context, config: Config) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/tsdown.config.ts
pub fn excel_license_banner() -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/tsdown.config.ts
pub fn pdf_license_files(root: String) -> Vec<String> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/tsdown.config.ts
pub fn pdf_license_banner() -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/client/ui-sidebar-documentpreview/tsdown.config.ts
pub fn pdf_assets() -> String {
    todo!("port exact TypeScript body from migration IR")
}
