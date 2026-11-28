//! Migration unit `u017b`: Web application shell/build compatibility behavior.
//!
//! The assigned TypeScript surface is not React presentation: it is the web
//! entry boot contract, worker-preview locator, Node-module failure shim,
//! install-icon generation, KaTeX/font asset build transform, deterministic
//! bundle layout and preview emission, product input isolation, and the
//! reasoning-storm stress harness. The native implementation keeps those
//! behaviors platform-neutral; GPUI or native build adapters own DOM/browser
//! integration at their own boundaries.

pub mod boot;
pub mod icons;
pub mod isolation;
pub mod katex;
pub mod stress;
pub mod vite;

pub use boot::{
    BootFailureDisposition, BootFailureEffect, DesktopBootGate, DesktopBootPlan, DesktopBootReady,
    DesktopTransport, IndexInjection, IndexInjectionEffect, IndexInjectionPlacement,
    IndexInjectionSink, LoadHookContext, MISSING_BOOT_READINESS_ERROR, MISSING_ROOT_ERROR,
    NODE_MODULE_BROWSER_ERROR, PREVIEW_IMAGE_PREFIX, PREVIEW_WORKER_NAME, WORKER_IMAGE_FILE_NAME,
    WebBootError, WebEntryBootFacts, WebEntryMode, WorkerPreviewBootstrap, apply_index_injections,
    boot_failure_disposition, create_node_module_stub_error, create_require,
    index_injection_effects, preview_default_image, preview_image_path, report_failure_effect,
    require_boot_readiness, require_root_element, validate_entry_boot, worker_preview_bootstrap,
};
pub use icons::{
    APP_ICON_VARIANTS, AppIconError, AppIconKind, AppIconVariant, ICON_OUTPUT_DIRECTORY,
    ICON_OUTPUT_DIRECTORY as ICON_OUTPUT_DIRECTORY_PATH, IconRenderPlan, MASKABLE_ARTWORK_SCALE,
    MASKABLE_SAFE_RADIUS_RATIO, RENDER_SCALE, RenderedAppIcon, SOURCE_DENSITY, TILE_CENTER_X,
    TILE_CENTER_Y, TILE_CORNER_RADIUS, TILE_EDGE, TILE_INSET_X, TILE_INSET_Y, TILE_SOURCE,
    about_center, app_icons_completion_message, cropped_root, document_for_variant,
    maskable_document, render_app_icons, render_app_icons_blocking, render_plan, render_png,
    reparent, rounded_document, tile_document, write_app_icons,
};
pub use isolation::{
    ANALYSIS_WRITE_ERROR, AssetReferenceType, BrowserDependencyAnalysisPlugin,
    BundleInputIsolation, CSS_INSTRUMENTATION_ERROR, DEPENDENCY_ANALYSIS_PLUGIN,
    EXPERIMENTAL_PACKAGE_NAME_EXCEPTIONS, EXPERIMENTAL_PACKAGE_NAME_PREFIX,
    PRODUCT_BUNDLE_ISOLATION_PLUGIN, PRODUCT_CHUNK_INPUTS_PLUGIN,
    ProductWebBundleIsolationController, WORKER_BUILD_INPUTS_PLUGIN, WebModuleInfo, WebOutputAsset,
    WebOutputBundle, WebOutputChunk, WebOutputItem, WebProductBundleIsolation, WebViteMetadata,
    browser_dependency_analysis, dependency_analysis_active, has_experimental_package_reference,
    is_experimental_package_name, physical_bundle_input, product_web_bundle_isolation_plugin_names,
    require_css_instrumentation, require_non_writing_analysis,
};
pub use katex::{
    KATEX_WOFF2_ERROR, KATEX_WOFF2_PLUGIN_NAME, KatexTransformOutput, KatexWoff2FontsPlugin,
    WebBuildError, filter_font_face_body, is_katex_stylesheet_id, katex_woff2_fonts,
    transform_katex_stylesheet,
};
pub use stress::{
    BATCH_IN_FLIGHT_ERROR, CHUNK_COUNT, CHUNK_INTERVAL_MS, CHUNKS_PER_INTERVAL, FinishReason,
    MAIN_THREAD_DELAY_BUDGET_MS, MARKER, MODEL, NO_BATCH_ERROR, ONE_CALL_ERROR, PROVIDER,
    ReasoningBlock, ReasoningChunkStormState, ReasoningStressAdapter, ReasoningStressReport,
    StressBrowserReport, StressError, StressProbe, StressStreamChunk, reasoning_stress_report_line,
};
pub use vite::{
    ASSET_ENTRY_FILE_NAMES, BOOT_GRAMMAR_FILES, BOOTSTRAP_INPUT, BRAND_FONT_LICENSE_OUTPUT,
    BRAND_FONT_LICENSE_PLUGIN, BRAND_FONT_LICENSE_SOURCE, CLIENT_DOCUMENT_TITLE_PLUGIN,
    DEFAULT_CLIENT_TITLE, EMIT_PREVIEW_PAGE_PLUGIN, EmitPreviewPage, EmittedAsset,
    FONT_ASSET_FILE_NAMES, FONT_EXTENSIONS, INDEX_INPUT, LANGUAGE_CHUNK_FILE_NAMES,
    NODE_MODULE_ALIAS_FIND, NODE_MODULE_ALIAS_REPLACEMENT, ORDINARY_ASSET_FILE_NAMES,
    PREVIEW_ENTRY_FILE_NAMES, PreviewChunk, REJECT_STANDALONE_SERVE_PLUGIN, RESOLVE_DEDUPE,
    STANDALONE_ERROR, VENDOR_PACKAGES, WEB_BUILD_BASE, WEB_BUILD_PLUGIN_ORDER, WEB_BUILD_SOURCEMAP,
    WEB_BUILD_TARGET, asset_file_name, brand_font_license_asset, chunk_file_name,
    client_build_environment_defines, client_document_title, entry_file_name, escape_html_text,
    manual_chunk, npm_package_of, reject_standalone_serve, transform_index_html_title,
    web_build_defines,
};
