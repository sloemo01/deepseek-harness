// GENERATED MIGRATION SKELETON — complete exact behavior from IR.
#![allow(dead_code)]


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct CommonJsParent {
    pub filename: Option<String>,
    pub parent: Option<CommonJsParent>,
    pub paths: Option<Vec<String>>,
}


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct CommonJsOptions {
    pub paths: Option<Vec<String>>,
    pub conditions: Option<ReadonlySet>,
}


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct CommonJsModule {

}


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct InternalModules {
    pub esm: ModuleLoaderV1ModuleLoaderV2,
    #[serde(rename = "esmDefaultResolve")]
    pub esm_default_resolve: SpecifierStringContextParentURLStringConditionsReadonlyStringResolveResult,
    #[serde(rename = "esmConditions")]
    pub esm_conditions: Vec<String>,
    pub cjs: CommonJsModule,
    #[serde(rename = "cjsConditions")]
    pub cjs_conditions: ReadonlySet,
    pub modern: bool,
}


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
pub type EsmResolve = RequestStringParentStringUndefinedAttributesImportAttributesResolveResultPromise;


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
pub type ResolutionRoute = ReadonlyKindInterceptionReadonlyEntryRuntimeResolutionEntryReadonlyAfterStringReadonlyKindNativeAfterInterceptionReadonlyParentStringReadonlyKindNativeReadonlyPackageDirString;


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ResolutionRouteState {
    pub route: ResolutionRoute,
    #[serde(rename = "packageDir")]
    pub package_dir: Option<String>,
    pub esm: Option<ResolveResult>,
    pub cjs: Option<String>,
}


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct CommonJsLookup {
    pub cacheable: bool,
}


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct LayerPositions {
    #[serde(rename = "localPrefix")]
    pub local_prefix: String,
    #[serde(rename = "nativeAfter")]
    pub native_after: String,
    pub after: String,
}


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
pub type InterceptionLayer = LayerPositionsReadonlyKindProfileReadonlyActiveBooleanReadonlyKindLinked;


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ParentRoutes {
    pub parent: String,
    pub layer: InterceptionLayer,
    pub requests: std::collections::HashMap<String, ResolutionRouteState>,
    #[serde(rename = "selfReferenceName")]
    pub self_reference_name: Option<StringFalse>,
}


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
pub type ResolutionRoutes = std::collections::HashMap<String, ParentRoutesFalse>;


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct CompiledEntry {
    #[serde(rename = "realDir")]
    pub real_dir: String,
}


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct CompiledResolution {
    pub entries: ReadonlyMap,
    #[serde(rename = "profilesDir")]
    pub profiles_dir: String,
    #[serde(rename = "profileDir")]
    pub profile_dir: Option<String>,
    #[serde(rename = "profilePaths")]
    pub profile_paths: Vec<String>,
    pub profile: Vec<String>,
    #[serde(rename = "installationPaths")]
    pub installation_paths: Vec<String>,
    #[serde(rename = "linkedPaths")]
    pub linked_paths: Vec<String>,
    #[serde(rename = "localPackageNames")]
    pub local_package_names: ReadonlySet,
    #[serde(rename = "esmRoutes")]
    pub esm_routes: ResolutionRoutes,
    #[serde(rename = "cjsRoutes")]
    pub cjs_routes: ResolutionRoutes,
}


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct RuntimeInterception {

}


// source: packages/boot/app-boot/src/profile-resolution/service.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct PluginPackage {
    pub name: String,
    pub version: Option<String>,
    pub dir: String,
    #[serde(rename = "manifestPath")]
    pub manifest_path: String,
    pub manifest: std::collections::HashMap<String, serde_json::Value>,
}


// source: packages/boot/app-boot/src/profile-resolution/service.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct PluginPackagesConfig {
    pub resolution: Option<RuntimeResolution>,
}
