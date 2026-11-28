// GENERATED MIGRATION SKELETON — complete exact behavior from IR.
#![allow(dead_code, unused_variables)]


// source: packages/boot/app-boot/src/profile-resolution/legacy-links.ts
pub fn is_packaged_executable() -> bool {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/boot/app-boot/src/profile-resolution/legacy-links.ts
pub fn real_module_directory(path: String) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/boot/app-boot/src/profile-resolution/legacy-links.ts
pub fn real_module_file(path: String) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
pub fn bare_package_name(request: String) -> Option<String> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
pub fn real_spellings(path: String) -> Vec<String> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
pub fn canonical_path(path: String) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
pub fn prefixes(path: String) -> Vec<String> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
pub fn compile_resolution(resolution: RuntimeResolution) -> CompiledResolution {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
pub fn compute_profile_layer(dir: String, active: bool) -> InterceptionLayer {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
pub fn find_interception_layer(path: String, resolution: CompiledResolution) -> Option<InterceptionLayer> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
pub fn read_peer_names(directory: String) -> ReadonlySet {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
pub fn starts_within(path: String, roots: Vec<String>) -> bool {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
pub fn profile_child(path: String, tree_prefix: String) -> String {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
pub fn native_package_dir(parent: String, name: String) -> Option<String> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
pub fn local_package_candidate(search_path: String, name: String, flavor: String) -> Option<String> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
pub fn self_reference_name(parent: String) -> Option<StringFalse> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
pub fn package_imports_target(parent: String, request: String, conditions: Iterable) -> Option<serde_json::Value> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
pub fn package_search_paths(entry: RuntimeResolutionEntry, request: String, cjs: CommonJsModule) -> Vec<String> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
pub fn local_candidate_owns_resolution(candidate: String, resolved: String, request: String, name: String) -> bool {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
pub fn is_unselected_package_miss(error: serde_json::Value) -> bool {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
pub fn same_resolution(left: String, right: String) -> bool {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
pub fn spellings(dir: String) -> Vec<String> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
pub fn internal_modules() -> InternalModules {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
pub fn replace_error_message(error: Error, message: String) -> () {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
pub fn throw_with_importer(error: serde_json::Value, routed_parent: String, parent: String) -> Never {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
pub fn throw_without_cjs_anchor(error: serde_json::Value, anchor: String) -> Never {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
pub fn install_runtime_interception(resolution: RuntimeResolution) -> RuntimeInterception {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/boot/app-boot/src/profile-resolution/resolver.ts
pub fn register_worker_resolution(resolution: RuntimeResolution) -> Void {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/boot/app-boot/src/profile-resolution/service.ts
pub fn read_package(dir: String, fallback_name: String) -> Option<PluginPackage> {
    todo!("port exact TypeScript body from migration IR")
}


// source: packages/boot/app-boot/src/profile-resolution/service.ts
pub fn package_dir_from_parent(name: String, parent_url: String) -> Option<String> {
    todo!("port exact TypeScript body from migration IR")
}
