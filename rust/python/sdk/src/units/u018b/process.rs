use super::{Client, SdkError};
use dsh_prelude::{
    anyhow::{Context, Result, ensure},
    serde_json::{Map, Value},
    tokio::{
        self,
        process::{Child, Command},
        task::JoinHandle,
    },
};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    path::{Path, PathBuf},
    process::{ExitStatus, Stdio},
    time::Duration,
};

pub struct SdkConfig {
    pub profile: String,
    pub patches: Vec<PathBuf>,
    pub dsh_home: Option<PathBuf>,
    pub cwd: Option<PathBuf>,
    pub env: BTreeMap<OsString, OsString>,
    pub shutdown_timeout: Duration,
}

impl Default for SdkConfig {
    fn default() -> Self {
        Self {
            profile: "sdk".into(),
            patches: Vec::new(),
            dsh_home: None,
            cwd: None,
            env: BTreeMap::new(),
            shutdown_timeout: Duration::from_secs(1),
        }
    }
}

pub struct SdkProcess {
    child: Child,
    client: Client,
    tasks: Vec<JoinHandle<()>>,
    shutdown_timeout: Duration,
}

impl SdkProcess {
    /// The SDK caller selects the installed native carrier or an explicit dsh binary.
    pub fn start(binary: &Path, config: &SdkConfig) -> Result<Self> {
        let mut command = Command::new(absolute(binary)?);
        command
            .args(["--profile", &config.profile])
            .envs(&config.env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        for patch in &config.patches {
            command.arg("--patch").arg(absolute(patch)?);
        }
        if let Some(cwd) = &config.cwd {
            command.current_dir(std::path::absolute(cwd)?);
        }
        if let Some(home) = &config.dsh_home {
            ensure!(
                !home.as_os_str().to_string_lossy().trim().is_empty(),
                "HarnessConfig requires a non-empty dsh_home"
            );
            command.env("DSH_HOME", absolute(home)?);
        } else {
            let requested_home = config
                .env
                .get(&OsString::from("DSH_HOME"))
                .cloned()
                .or_else(|| std::env::var_os("DSH_HOME"));
            ensure!(
                requested_home.is_some_and(|home| !home.to_string_lossy().trim().is_empty()),
                "HarnessConfig requires an explicit dsh_home or non-empty DSH_HOME; the SDK never uses ~/.dsh implicitly"
            );
        }
        let mut child = command
            .spawn()
            .with_context(|| format!("launching {}", binary.display()))?;
        let (client, tasks) = Client::attach(
            child.stdout.take().expect("piped stdout"),
            child.stdin.take().expect("piped stdin"),
            child.stderr.take().expect("piped stderr"),
        );
        Ok(Self {
            child,
            client,
            tasks,
            shutdown_timeout: config.shutdown_timeout,
        })
    }

    pub fn client(&self) -> Client {
        self.client.clone()
    }

    /// Initialize the runtime and close it if the handshake fails.
    pub async fn initialize(
        self,
        payload: Map<String, Value>,
        timeout: Duration,
    ) -> Result<(Self, Value), SdkError> {
        match self
            .client
            .request("initialize", Some(payload), Some(timeout))
            .await
        {
            Ok(response @ Value::Object(_)) => Ok((self, response)),
            result => {
                let _ = self.close().await;
                Err(result.err().unwrap_or_else(|| {
                    SdkError::Protocol("initialize requires an object response".into())
                }))
            }
        }
    }

    /// Ask the runtime to flush durable state before escalating to process termination.
    pub async fn close(mut self) -> Result<ExitStatus> {
        let budget = self.shutdown_timeout;
        let acknowledged = self
            .client
            .request::<Map<String, Value>>("shutdown", None, Some(budget))
            .await
            .is_ok();
        let _ = tokio::time::timeout(budget, self.client.close_input()).await;
        let status = if acknowledged {
            tokio::time::timeout(budget, self.child.wait()).await.ok()
        } else {
            self.child.try_wait()?.map(Ok)
        };
        let status = match status {
            Some(status) => status?,
            None => {
                terminate(&mut self.child)?;
                match tokio::time::timeout(budget, self.child.wait()).await {
                    Ok(status) => status?,
                    Err(_) => {
                        self.child.kill().await?;
                        self.child.wait().await?
                    }
                }
            }
        };
        self.client.disconnect("DeepSeek Harness runtime closed");
        for task in self.tasks.drain(..) {
            task.abort();
            let _ = task.await;
        }
        Ok(status)
    }
}

impl Drop for SdkProcess {
    fn drop(&mut self) {
        self.client.disconnect("DeepSeek Harness runtime closed");
        for task in &self.tasks {
            task.abort();
        }
    }
}

fn terminate(child: &mut Child) -> std::io::Result<()> {
    #[cfg(unix)]
    if let Some(id) = child.id() {
        use nix::{
            errno::Errno,
            sys::signal::{Signal, kill},
            unistd::Pid,
        };
        let pid = i32::try_from(id).map_err(std::io::Error::other)?;
        return match kill(Pid::from_raw(pid), Signal::SIGTERM) {
            Ok(()) | Err(Errno::ESRCH) => Ok(()),
            Err(error) => Err(error.into()),
        };
    }
    child.start_kill()
}

fn absolute(path: &Path) -> std::io::Result<PathBuf> {
    let expanded = path
        .strip_prefix("~")
        .ok()
        .and_then(|rest| std::env::home_dir().map(|home| home.join(rest)));
    std::path::absolute(expanded.as_deref().unwrap_or(path))
}
