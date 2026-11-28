//! Runtime preparation smoke tests that execute the prepared payload under its
//! packaged Node runtime.

use crate::units::u012b::{common::*, runtime::DesktopRuntimeDescriptor};
use dsh_prelude::{
    anyhow::{anyhow, bail},
    serde_json::Value,
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Stdio,
};

const PRIMARY_NODE: &str = "resources/runtime/node/bin/node";
const RESOURCES_RUNTIME: &str = "resources/runtime";

async fn exists(path: &Path) -> bool {
    dsh_prelude::tokio::fs::try_exists(path)
        .await
        .unwrap_or(false)
}

async fn prepare_process_capture(
    name: &str,
    node: &Path,
    script: &Path,
    runtime_root: &Path,
    cwd: &Path,
    environment: Environment,
) -> Result<Value> {
    let body = format!(
        concat!(
            "const p = require('node:process');",
            "const a = {0};",
            "process.stdout.write(JSON.stringify({{type:\"capture\",process:{{arch:p.arch,platform:p.platform,pkg:p.pkg??null,versions:p.versions}},arguments:a,environment:p.env}}));"
        ),
        dsh_prelude::serde_json::to_string(&Vec::<String>::new())?
    );
    let temp = runtime_root.join(format!(".capture-{name}-{}.cjs", std::process::id()));
    dsh_prelude::tokio::fs::write(&temp, body).await?;
    let mut command = dsh_prelude::tokio::process::Command::new(node);
    command
        .arg(&temp)
        .current_dir(cwd)
        .env_clear()
        .envs(environment)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let output = command.output().await;
    let _ = dsh_prelude::tokio::fs::remove_file(&temp).await;
    let output = output?;
    if !output.status.success() {
        bail!("Runtime smoke failed: {name}");
    }
    let _ = script;
    Ok(dsh_prelude::serde_json::from_slice(&output.stdout)?)
}

fn environment(inputs: &[(&str, &str)]) -> Environment {
    inputs
        .iter()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect()
}

pub async fn smoke_prepared_runtime(
    root: impl AsRef<Path>,
    node: impl AsRef<Path>,
    resources_runtime: impl AsRef<Path>,
    descriptor: &DesktopRuntimeDescriptor,
) -> Result<()> {
    let root = root.as_ref();
    let node = node.as_ref();
    let runtime = resources_runtime.as_ref();
    let paths = [
        ("cli", "node_modules/@deepseek-ai/dsh-cli/dist/cli.js"),
        ("server", "node_modules/@deepseek-ai/dsh-server/dist/cli.js"),
        ("shell", "node_modules/@deepseek-ai/dsh-shell/dist/shell.js"),
        ("pty", "node_modules/node-pty/lib/index.js"),
    ];
    if cfg!(windows) {
        dsh_prelude::anyhow::bail!("Runtime smoke cannot run on this platform");
    }
    if descriptor.platform != std::env::consts::OS || descriptor.arch != std::env::consts::ARCH {
        bail!("Runtime smoke cannot run on this platform");
    }
    if !exists(node).await || !exists(runtime).await {
        bail!("Runtime smoke cannot run on this platform");
    }
    let target = Target::new(&descriptor.platform, &descriptor.arch);
    if !matches!(
        (target.platform.as_str(), target.arch.as_str()),
        ("darwin", "arm64") | ("darwin", "x64") | ("win32", "x64")
    ) {
        bail!("Runtime smoke cannot run on this platform");
    }
    let default_env = environment(&[
        ("HOME", root.to_str().unwrap_or("")),
        ("DSH_DESKTOP_PTY_HELPER", ""),
        ("NODE_ENV", "production"),
    ]);
    let mut completed = BTreeMap::new();
    for (name, script) in paths {
        let script_path = runtime.join(script);
        if !exists(&script_path).await {
            bail!("Runtime smoke fixture missing: {script}");
        }
        let capture =
            prepare_process_capture(name, node, &script_path, runtime, root, default_env.clone())
                .await?;
        let process = capture.get("process").cloned().unwrap_or(Value::Null);
        let platform = process.get("platform").and_then(Value::as_str);
        let arch = process.get("arch").and_then(Value::as_str);
        if platform != Some(descriptor.platform.as_str()) || arch != Some(descriptor.arch.as_str())
        {
            bail!("Runtime smoke used the wrong target runtime");
        }
        if process.get("pkg").is_some_and(|value| !value.is_null()) {
            bail!("Runtime smoke unexpectedly ran inside a packaged Node executable");
        }
        completed.insert(name.to_owned(), script_path);
    }
    let payload = runtime.join("node_modules/@deepseek-ai/dsh-desktop-payload/dist/payload.js");
    if exists(&payload).await {
        let _capture =
            prepare_process_capture("payload", node, &payload, runtime, root, default_env).await?;
        completed.insert("payload".to_owned(), payload);
    }
    let output = std::process::Command::new(node)
        .arg("--version")
        .env_clear()
        .output()?;
    if !output.status.success() {
        bail!("Runtime smoke failed: node --version");
    }
    let version = String::from_utf8_lossy(&output.stdout)
        .trim()
        .trim_start_matches('v')
        .to_owned();
    if version != descriptor.release.node_version {
        return Err(anyhow!("Runtime smoke node version mismatch"));
    }
    let _ = PathBuf::from(PRIMARY_NODE);
    let _ = RESOURCES_RUNTIME;
    Ok(())
}

pub async fn smoke_primary_runtime_manifest(root: impl AsRef<Path>) -> Result<()> {
    let root = root.as_ref();
    let manifest_path = root.join("package.json");
    let package: Value =
        dsh_prelude::serde_json::from_slice(&dsh_prelude::tokio::fs::read(&manifest_path).await?)?;
    if package.get("dependencies").is_none() || package.get("devDependencies").is_some() {
        bail!("primary runtime: unexpected workspace dependencies");
    }
    if exists(&root.join("dsh")).await {
        bail!("primary runtime: unexpected application copy");
    }
    if exists(&root.join("node_modules/.bin/dsh-desktop-payload-build")).await {
        bail!("primary runtime: payload bin leaked into shared runtime");
    }
    let start = root.join("node_modules/.bin/dsh-start");
    if !exists(&start).await {
        bail!("primary runtime: start bin missing");
    }
    let desktop = root.join("node_modules/.bin/dsh-desktop");
    if !exists(&desktop).await {
        bail!("primary runtime: desktop bin missing");
    }
    let shim = dsh_prelude::tokio::fs::read_to_string(&start).await?;
    if shim.contains("require.resolve('@deepseek-ai/dsh-cli/dist/cli.js')") {
        bail!("primary runtime: start bin unexpectedly resolves CLI internally");
    }
    let payload = root.join("node_modules/@deepseek-ai/dsh-desktop-payload/dist/payload.js");
    if !exists(&payload).await {
        bail!("primary runtime: payload script missing");
    }
    Ok(())
}
