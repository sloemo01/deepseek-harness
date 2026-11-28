//! Packaged-runtime smoke orchestration and Office skill validation.
//!
//! Host startup, packaged HTTP transport, and package-manager process
//! supervision belong to other migration units. This module keeps the exact
//! filesystem/message/probe contract here and exposes narrow facades for those
//! cross-lane capabilities instead of editing their owners.

use super::support::{Environment, Result};
use base64::Engine;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

pub const OFFICE_SKILLS: [&str; 1] = ["office"];

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct OfficeSkillProbe {
    pub name: String,
    pub bytes: usize,
}

/// Require the bundled `office` skill to be listed and loaded with a nonempty body.
pub fn assert_office_skills_loadable(results: &[OfficeSkillProbe]) -> Result<()> {
    if !OFFICE_SKILLS.iter().all(|name| {
        results
            .iter()
            .any(|skill| skill.name == *name && skill.bytes > 0)
    }) {
        return Err(format!(
            "desktop runtime: packaged Office skills are not loadable: {}",
            dsh_prelude::serde_json::to_string(results).unwrap_or_else(|_| "[]".to_string())
        ));
    }
    Ok(())
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SharedPackageDescriptor {
    pub name: String,
    pub version: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct DesktopRuntimeDescriptor {
    #[serde(rename = "sharedPackages")]
    pub shared_packages: Vec<SharedPackageDescriptor>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SmokeHostReady {
    pub url: String,
    pub authentication_cookie: String,
}

pub trait SmokeHostProcess {
    fn start(&mut self) -> Result<SmokeHostReady>;
    fn stop(&mut self) -> Result<()>;
}

pub struct SmokeHostRequest {
    pub node: PathBuf,
    pub root: PathBuf,
    pub profile: PathBuf,
    pub environment: Environment,
    pub resources_runtime: PathBuf,
}

pub struct SmokeCommandOutput {
    pub stdout: String,
    pub stderr: String,
}

pub struct SmokeHttpResponse {
    pub status: u16,
    pub body: Vec<u8>,
}

impl SmokeHttpResponse {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

/// Narrow host/platform seam required by the smoke script. Production adapters
/// must preserve the oracle's timeouts and process environment exactly.
pub trait SmokePlatform {
    fn create_host(&self, request: SmokeHostRequest) -> Result<Box<dyn SmokeHostProcess>>;
    fn create_plugin_profile(&self, profile: &Path) -> Result<()>;
    fn run_cli(
        &self,
        node: &Path,
        args: &[String],
        cwd: &Path,
        environment: &Environment,
    ) -> Result<SmokeCommandOutput>;
    fn run_office_fixture_generator(
        &self,
        python: &Path,
        home: &Path,
        environment: &Environment,
    ) -> Result<()>;
    fn http_get(&self, url: &str, cookie: &str, timeout_seconds: u64) -> Result<SmokeHttpResponse>;
    fn primary_python(&self, resources_runtime: &Path) -> Result<PathBuf>;
}

fn copy_dir_recursive(source: &Path, destination: &Path) -> Result<()> {
    fs::create_dir_all(destination)
        .map_err(|error| format!("desktop runtime: cannot copy plugin: {error}"))?;
    for entry in fs::read_dir(source)
        .map_err(|error| format!("desktop runtime: cannot copy plugin: {error}"))?
    {
        let entry =
            entry.map_err(|error| format!("desktop runtime: cannot copy plugin: {error}"))?;
        let target = destination.join(entry.file_name());
        let file_type = entry
            .file_type()
            .map_err(|error| format!("desktop runtime: cannot copy plugin: {error}"))?;
        if file_type.is_dir() {
            copy_dir_recursive(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)
                .map_err(|error| format!("desktop runtime: cannot copy plugin: {error}"))?;
        }
    }
    Ok(())
}

fn smoke_host_environment(home: &Path, environment: &Environment) -> Environment {
    let mut output = Environment::new();
    let package_manager = regex::Regex::new(r"(?i)^(?:npm|pnpm|corepack)_").unwrap();
    for (name, value) in environment {
        if !package_manager.is_match(name) {
            output.insert(name.clone(), value.clone());
        }
    }
    let home_text = home.to_string_lossy().into_owned();
    for name in [
        "DSH_HOME",
        "HOME",
        "USERPROFILE",
        "XDG_CONFIG_HOME",
        "XDG_CACHE_HOME",
        "XDG_STATE_HOME",
        "APPDATA",
        "LOCALAPPDATA",
    ] {
        output.insert(name.to_string(), home_text.clone());
    }
    output.insert(
        "npm_config_userconfig".to_string(),
        home.join("npmrc").to_string_lossy().into_owned(),
    );
    output.insert(
        "npm_config_globalconfig".to_string(),
        home.join("npmrc").to_string_lossy().into_owned(),
    );
    output.insert(
        "npm_config_store_dir".to_string(),
        home.join("store").to_string_lossy().into_owned(),
    );
    output.insert(
        "npm_config_enable_global_virtual_store".to_string(),
        "false".to_string(),
    );
    output
}

fn make_temp_home() -> Result<PathBuf> {
    for index in 0..100 {
        let path =
            std::env::temp_dir().join(format!("dsh-desktop-smoke-{}-{index}", std::process::id()));
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(format!(
                    "desktop runtime: cannot allocate smoke home: {error}"
                ));
            }
        }
    }
    Err("desktop runtime: cannot allocate smoke home".to_string())
}

fn remove_home_with_retries(home: &Path) -> Result<()> {
    let mut last = None;
    for _ in 0..20 {
        match fs::remove_dir_all(home) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => {
                last = Some(error);
                thread::sleep(Duration::from_millis(50));
            }
        }
    }
    Err(format!(
        "desktop runtime: smoke home cleanup failed: {}",
        last.map(|error| error.to_string()).unwrap_or_default()
    ))
}

fn write_file(path: &Path, contents: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            format!("desktop runtime: cannot write {}: {error}", path.display())
        })?;
    }
    fs::write(path, contents)
        .map_err(|error| format!("desktop runtime: cannot write {}: {error}", path.display()))
}

fn external_plugin_source(installed_plugin: &Path, inputs_json: &str) -> String {
    let installed = dsh_prelude::serde_json::to_string(&installed_plugin.to_string_lossy())
        .unwrap_or_else(|_| "\"\"".into());
    format!(
        r#"
import {{ Context }} from '@deepseek-ai/cordis'
import {{ inspect }} from 'node:util'
import {{ readFile }} from 'node:fs/promises'
export function apply(ctx) {{
  if (!(ctx instanceof Context)) throw new Error('desktop runtime: external plugin loaded another Cordis instance')
  ctx.effect(() => ctx.webServer.register({{ kind: 'exact', path: '/desktop-smoke',
    handler(_request, response) {{ response.end('plugin route ready') }} }}))
  ctx.effect(() => ctx.webServer.register({{ kind: 'exact', path: '/desktop-smoke-install',
    async handler(_request, response) {{
      try {{
        response.end(JSON.stringify(await ctx.pluginManager.installBundle({installed})))
      }} catch (error) {{
        response.statusCode = 500
        response.end(inspect(error, {{ depth: 5 }}))
      }}
    }} }}))
  ctx.effect(() => ctx.webServer.register({{ kind: 'exact', path: '/desktop-smoke-skills',
    async handler(_request, response) {{
      try {{
        const names = ["office"]
        const listed = new Set((await ctx.skills.list()).map(skill => skill.name))
        const loaded = await Promise.all(names.map(async name => {{
          const skill = listed.has(name) ? await ctx.skills.get(name) : undefined
          return {{ name, bytes: skill?.content.length ?? 0 }}
        }}))
        response.end(JSON.stringify(loaded))
      }} catch (error) {{
        response.statusCode = 500
        response.end(inspect(error, {{ depth: 5 }}))
      }}
    }} }}))
  for (const input of {inputs_json}) {{
    ctx.effect(() => ctx.webServer.register({{ kind: 'exact', path: '/desktop-smoke-office/' + input.extension,
      async handler(_request, response) {{
        try {{
          const bytes = Buffer.from(input.bytes, 'base64')
          const result = await ctx.officeKit.convert({{ extension: input.extension, priority: 'foreground',
            source: {{ key: 'desktop-smoke-' + input.extension, version: 'fixture', bytes: bytes.length,
              async read() {{ return {{ bytes, version: 'fixture' }} }} }} }})
          response.end(Buffer.from(result.pdf))
        }} catch (error) {{
          response.statusCode = 500
          response.end(inspect(error, {{ depth: 5 }}))
        }}
      }} }}))
    ctx.effect(() => ctx.webServer.register({{ kind: 'exact', path: '/desktop-smoke-office-operations/' + input.extension,
      async handler(_request, response) {{
        try {{
          const bytes = Buffer.from(input.bytes, 'base64')
          const source = (operation) => ({{ key: 'desktop-smoke-' + operation + '-' + input.extension, version: 'fixture', bytes: bytes.length,
            async read() {{ return {{ bytes, version: 'fixture' }} }} }})
          const rendered = await ctx.officeKit.renderImages({{ extension: input.extension, source: source('images'),
            maxImages: 4, maxPixels: 16777216, maxDimension: 8192, maxBytes: 64 * 1024 * 1024 }})
          const format = {{ docx: 'odt', xlsx: 'ods', pptx: 'odp' }}[input.extension]
          const converted = await ctx.officeKit.convertTo({{ extension: input.extension, format,
            source: source('convert'), output: {{ owner: 'desktop-smoke', name: 'converted.' + format }} }})
          const recalculated = input.extension === 'xlsx'
            ? await ctx.officeKit.recalculate({{ extension: 'xlsx', format: 'xlsx', source: source('recalculate'),
              output: {{ owner: 'desktop-smoke', name: 'recalculated.xlsx' }} }})
            : undefined
          response.end(JSON.stringify({{
            images: rendered.images.map(image => Buffer.from(image.png.subarray(0, 8)).toString('hex')),
            converted: (await readFile(converted.path)).subarray(0, 4).toString('hex'),
            recalculated: recalculated === undefined ? null : (await readFile(recalculated.path)).subarray(0, 4).toString('hex'),
          }}))
        }} catch (error) {{
          response.statusCode = 500
          response.end(inspect(error, {{ depth: 5 }}))
        }}
      }} }}))
  }}
}}
"#
    )
}

/// Run the packaged runtime smoke. This follows the oracle's ordering: CLI
/// offline add/remove, Office fixture creation, external-plugin creation,
/// frontend admission, dynamic bundle installation, skill loading, PDF
/// conversion, image rendering, format conversion, and XLSX recalculation.
pub async fn smoke_desktop_runtime(
    root: impl AsRef<Path>,
    node: impl AsRef<Path>,
    runtime: &DesktopRuntimeDescriptor,
    environment: Environment,
    resources_runtime: impl AsRef<Path>,
    platform: &dyn SmokePlatform,
) -> Result<()> {
    let root = root.as_ref().to_path_buf();
    let node = node.as_ref().to_path_buf();
    let resources_runtime = resources_runtime.as_ref().to_path_buf();
    let home = make_temp_home()?;
    let outcome = async {
        let profile = home.join("profiles").join("desktop");
        fs::create_dir_all(&profile).map_err(|error| format!("desktop runtime: cannot create smoke profile: {error}"))?;
        let host_environment = smoke_host_environment(&home, &environment);
        let mut host = platform.create_host(SmokeHostRequest {
            node: node.clone(),
            root: root.clone(),
            profile: profile.clone(),
            environment: host_environment.clone(),
            resources_runtime: resources_runtime.clone(),
        })?;
        let host_result = async {
            write_file(&home.join("npmrc"), "")?;
            platform.create_plugin_profile(&profile)?;
            let plugin_name = "desktop-runtime-smoke-plugin";
            let plugin = home.join(plugin_name);
            fs::create_dir_all(&plugin).map_err(|error| format!("desktop runtime: cannot create smoke plugin: {error}"))?;
            let installed_name = "desktop-installed-smoke-plugin";
            let installed_plugin = home.join(installed_name);
            fs::create_dir_all(&installed_plugin).map_err(|error| format!("desktop runtime: cannot create installed smoke plugin: {error}"))?;
            write_file(&installed_plugin.join("package.json"), &dsh_prelude::serde_json::to_string(&json!({
                "name": installed_name,
                "version": "1.0.0",
                "type": "module",
                "exports": "./index.js",
                "dsh": { "bundle": { "patch": "./bundle.yml" } },
            })).unwrap())?;
            write_file(&installed_plugin.join("index.js"), r#"
export function apply(ctx) {
  ctx.effect(() => ctx.webServer.register({ kind: 'exact', path: '/desktop-smoke-installed',
    handler(_request, response) { response.end('installed plugin ready') } }))
}
"#)?;
            write_file(&installed_plugin.join("bundle.yml"), &format!(
                "- insert:\n    - id: {installed_name}\n      name: {installed_name}\n      inject: [webServer]\n"
            ))?;
            let workspace = profile.join("pnpm-workspace.yaml");
            let mut workspace_text = fs::read_to_string(&workspace).unwrap_or_default();
            workspace_text.push_str("offline: true\nupdateNotifier: false\n");
            write_file(&workspace, &workspace_text)?;
            let cli = root.join("node_modules/@deepseek-ai/dsh-desktop-host/lib/cli.js");
            let run_cli = |args: &[&str]| {
                let mut argv = vec![
                    "--expose-internals".to_string(),
                    cli.to_string_lossy().into_owned(),
                    "plugin".to_string(),
                    "--profile".to_string(),
                    "desktop".to_string(),
                ];
                argv.extend(args.iter().map(|arg| (*arg).to_string()));
                let mut env = host_environment.clone();
                env.insert("ELECTRON_RUN_AS_NODE".to_string(), "1".to_string());
                platform.run_cli(&node, &argv, &home, &env)
            };
            run_cli(&["add", &format!("file:{}", installed_plugin.display()), "--offline", "--ignore-scripts"])?;
            let installed_entry = profile.join("node_modules").join(installed_name).join("index.js");
            if fs::read_to_string(&installed_entry).map_err(|error| format!("desktop runtime: CLI did not install the local plugin: {error}"))?
                != fs::read_to_string(installed_plugin.join("index.js")).unwrap_or_default()
            {
                return Err("desktop runtime: CLI did not install the local plugin".to_string());
            }
            run_cli(&["remove", installed_name])?;
            if installed_entry.exists() {
                return Err("desktop runtime: CLI did not remove the local plugin".to_string());
            }
            println!("desktop runtime: CLI offline plugin installation and removal passed");
            let python = platform.primary_python(&resources_runtime)?;
            platform.run_office_fixture_generator(&python, &home, &environment)?;
            let mut inputs = Vec::new();
            for extension in ["docx", "xlsx", "pptx"] {
                let bytes = fs::read(home.join(format!("input.{extension}")))
                    .map_err(|error| format!("desktop runtime: missing Office conversion input: {error}"))?;
                inputs.push(json!({
                    "extension": extension,
                    "bytes": base64::engine::general_purpose::STANDARD.encode(bytes),
                }));
            }
            let inputs_json = dsh_prelude::serde_json::to_string(&inputs).unwrap();
            let cordis = runtime
                .shared_packages
                .iter()
                .find(|entry| entry.name == "@deepseek-ai/cordis")
                .ok_or_else(|| "desktop runtime: missing shared Cordis package".to_string())?;
            write_file(&plugin.join("package.json"), &dsh_prelude::serde_json::to_string(&json!({
                "name": plugin_name,
                "version": "1.0.0",
                "type": "module",
                "exports": "./index.js",
                "peerDependencies": { "@deepseek-ai/cordis": cordis.version },
                "dsh": { "bundle": { "patch": "./bundle.yml" } },
            })).unwrap())?;
            write_file(&plugin.join("index.js"), &external_plugin_source(&installed_plugin, &inputs_json))?;
            write_file(&plugin.join("bundle.yml"), "- insert:\n    - id: desktop-runtime-smoke-plugin\n      name: desktop-runtime-smoke-plugin\n      inject: [webServer, officeKit, pluginManager, skills]\n")?;
            copy_dir_recursive(&plugin, &profile.join("node_modules").join(plugin_name))?;
            let manifest_path = profile.join("package.json");
            let mut manifest: dsh_prelude::serde_json::Value = dsh_prelude::serde_json::from_str(
                &fs::read_to_string(&manifest_path).map_err(|error| format!("desktop runtime: cannot read smoke profile manifest: {error}"))?,
            ).map_err(|error| format!("desktop runtime: cannot parse smoke profile manifest: {error}"))?;
            manifest["dependencies"][plugin_name] = json!(format!("file:{}", plugin.display()));
            let bundles = manifest["dsh"]["profile"]["bundles"].as_array_mut()
                .ok_or_else(|| "desktop runtime: smoke profile has no bundle list".to_string())?;
            bundles.push(json!(plugin_name));
            write_file(&manifest_path, &dsh_prelude::serde_json::to_string(&manifest).unwrap())?;
            write_file(&profile.join("cordis.patch.yml"), "- id: webserver\n  config:\n    host: 127.0.0.1\n    port: 0\n")?;
            let ready = host.start()?;
            let cookie = &ready.authentication_cookie;
            let base = ready.url.trim_end_matches('/');
            let response = platform.http_get(&format!("{base}/"), cookie, 120)?;
            if response.status != 200 || !response.text().contains("<html") {
                return Err("desktop runtime: packaged frontend smoke failed".to_string());
            }
            let plugin_response = platform.http_get(&format!("{base}/desktop-smoke"), cookie, 120)?;
            if plugin_response.text() != "plugin route ready" {
                return Err("desktop runtime: plugin HTTP route failed".to_string());
            }
            let installation = platform.http_get(&format!("{base}/desktop-smoke-install"), cookie, 120)?;
            let installation_result = installation.text();
            let installed = platform.http_get(&format!("{base}/desktop-smoke-installed"), cookie, 120)?;
            if !installation.ok() || !installed.ok() || installed.text() != "installed plugin ready" {
                return Err(format!(
                    "desktop runtime: bundled pnpm plugin installation failed: {installation_result}"
                ));
            }
            let skills = platform.http_get(&format!("{base}/desktop-smoke-skills"), cookie, 120)?;
            if !skills.ok() {
                return Err(format!("desktop runtime: Office skill loading failed: {}", skills.text()));
            }
            let loaded_skills: Vec<OfficeSkillProbe> = dsh_prelude::serde_json::from_slice(&skills.body)
                .map_err(|error| format!("desktop runtime: Office skill probe returned invalid JSON: {error}"))?;
            assert_office_skills_loadable(&loaded_skills)?;
            println!("desktop runtime: packaged Office skills listed and loaded");
            for input in &inputs {
                let extension = input["extension"].as_str().unwrap_or("");
                let converted = platform.http_get(&format!("{base}/desktop-smoke-office/{extension}"), cookie, 120)?;
                if !converted.ok() {
                    return Err(format!("desktop runtime: {extension} conversion failed: {}", converted.text()));
                }
                let text = String::from_utf8_lossy(&converted.body);
                let tail = String::from_utf8_lossy(&converted.body[converted.body.len().saturating_sub(1024)..]);
                if !regex::Regex::new(r"^%PDF-\d\.\d").unwrap().is_match(&text)
                    || !tail.trim_end().ends_with("%%EOF")
                {
                    return Err(format!("desktop runtime: invalid {extension} PDF output"));
                }
            }
            for input in &inputs {
                let extension = input["extension"].as_str().unwrap_or("");
                let operations = platform.http_get(
                    &format!("{base}/desktop-smoke-office-operations/{extension}"),
                    cookie,
                    240,
                )?;
                if !operations.ok() {
                    return Err(format!(
                        "desktop runtime: {extension} Office operations failed: {}",
                        operations.text()
                    ));
                }
                let result: dsh_prelude::serde_json::Value = dsh_prelude::serde_json::from_slice(&operations.body)
                    .map_err(|error| format!("desktop runtime: invalid {extension} Office operation JSON: {error}"))?;
                let images_valid = result["images"].as_array().is_some_and(|images| {
                    !images.is_empty() && images.iter().all(|signature| signature == "89504e470d0a1a0a")
                });
                let recalculated_valid = if extension == "xlsx" {
                    result["recalculated"] == "504b0304"
                } else {
                    result["recalculated"].is_null()
                };
                if !images_valid || result["converted"] != "504b0304" || !recalculated_valid {
                    return Err(format!(
                        "desktop runtime: invalid {extension} Office operation output: {result}"
                    ));
                }
            }
            println!("desktop runtime: DOCX, XLSX, PPTX to PDF, image rendering, conversion, and recalculation passed");
            Ok(())
        }.await;
        let stop_result = host.stop();
        match (host_result, stop_result) {
            (Err(error), _) => Err(error),
            (Ok(()), Err(error)) => Err(error),
            (Ok(()), Ok(())) => Ok(()),
        }
    }.await;
    let cleanup = remove_home_with_retries(&home);
    match (outcome, cleanup) {
        (Err(error), _) => Err(error),
        (Ok(()), Err(error)) => Err(error),
        (Ok(()), Ok(())) => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn office_skill_probe_requires_nonempty_office_body() {
        assert!(
            assert_office_skills_loadable(&[OfficeSkillProbe {
                name: "office".into(),
                bytes: 1
            }])
            .is_ok()
        );
        let results = [
            OfficeSkillProbe {
                name: "office".into(),
                bytes: 0,
            },
            OfficeSkillProbe {
                name: "other".into(),
                bytes: 10,
            },
        ];
        let error = assert_office_skills_loadable(&results).unwrap_err();
        assert!(error.contains("packaged Office skills are not loadable"));
        assert!(error.contains("other"));
    }
}
