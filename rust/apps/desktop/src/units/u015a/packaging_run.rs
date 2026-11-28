//! Rust port of `apps/desktop/scripts/packaging-run.mjs`: persist redacted packaging
//! evidence and terminate the owned stage tree on fatal signing failures.

use std::{
    collections::BTreeMap,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Instant,
};

use dsh_prelude::{chrono::Utc, serde_json};

pub const FATAL_NOTIFICATION: &str = "DSH_DESKTOP_PACKAGING_FATAL";

fn now_iso() -> String {
    Utc::now().to_rfc3339_opts(dsh_prelude::chrono::SecondsFormat::Millis, true)
}

/// Append one credential-free event before its corresponding operation starts.
/// `event` must only carry whitelisted fields, never command arguments or environments.
pub fn record_packaging_event(directory: &Path, event: &serde_json::Value) -> std::io::Result<()> {
    let mut object = serde_json::Map::new();
    object.insert("time".to_string(), serde_json::Value::String(now_iso()));
    object.insert(
        "pid".to_string(),
        serde_json::Value::Number(std::process::id().into()),
    );
    if let serde_json::Value::Object(fields) = event {
        for (key, value) in fields {
            object.insert(key.clone(), value.clone());
        }
    }
    let line = serde_json::to_string(&serde_json::Value::Object(object)).unwrap_or_default();
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(directory.join("events.jsonl"))?;
    file.write_all(line.as_bytes())?;
    file.write_all(b"\n")?;
    file.flush()
}

/// Publish the fatal marker before rejecting a signing operation.
pub fn fail_packaging_run(directory: &Path, reason: &str) {
    let payload = serde_json::json!({
        "time": now_iso(),
        "pid": std::process::id(),
        "reason": reason,
    });
    let write = std::fs::write(directory.join("fatal.json"), format!("{payload}\n"));
    let _ = write;
    eprintln!("\n{FATAL_NOTIFICATION}\n");
}

/// Names whose values are treated as secrets in child environments.
pub fn is_secret_environment_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    upper.contains("KEY")
        || upper.contains("SECRET")
        || upper.contains("TOKEN")
        || upper.contains("PASSWORD")
        || upper.contains("APPLE_ID")
}

/// Bounded streaming redactor that removes complete secrets even when process output
/// splits them across chunks.
pub struct PackagingOutputRedactor<F: FnMut(&str)> {
    values: Vec<String>,
    emit: F,
    buffer: String,
}

impl<F: FnMut(&str)> PackagingOutputRedactor<F> {
    pub fn new(secrets: &[String], emit: F) -> Self {
        let mut values: Vec<String> = secrets
            .iter()
            .filter(|value| !value.is_empty())
            .cloned()
            .collect();
        values.sort();
        values.dedup();
        values.sort_by_key(|v| std::cmp::Reverse(v.len()));
        Self {
            values,
            emit,
            buffer: String::new(),
        }
    }

    fn drain(&mut self, final_pass: bool) {
        let mut output = String::new();
        while !self.buffer.is_empty() {
            if let Some(matched) = self
                .values
                .iter()
                .find(|value| self.buffer.starts_with(value.as_str()))
                .cloned()
            {
                output.push_str("[REDACTED]");
                self.buffer.drain(..matched.len());
                continue;
            }
            if !final_pass
                && self
                    .values
                    .iter()
                    .any(|value| value.starts_with(self.buffer.as_str()))
            {
                break;
            }
            let ch = self.buffer.chars().next().unwrap();
            output.push(ch);
            self.buffer.drain(..ch.len_utf8());
        }
        if !output.is_empty() {
            (self.emit)(&output);
        }
    }

    pub fn write(&mut self, chunk: &[u8]) {
        self.buffer.push_str(&String::from_utf8_lossy(chunk));
        self.drain(false);
    }

    pub fn end(&mut self) {
        self.drain(true);
    }
}

/// Redact secrets from an in-memory string in one pass.
pub fn redact_text(text: &str, secrets: &[String]) -> String {
    let mut out = String::new();
    let mut redactor = PackagingOutputRedactor::new(secrets, |chunk| out.push_str(chunk));
    redactor.write(text.as_bytes());
    redactor.end();
    out
}

#[derive(Clone, Debug, Default)]
pub struct PackagingRunSettings {
    pub parallel: bool,
    pub secrets: Vec<String>,
}

pub struct StageOptions {
    pub cwd: PathBuf,
    pub env: BTreeMap<String, String>,
    pub timeout_ms: Option<u64>,
}

struct RunState {
    failed: AtomicBool,
    active: AtomicUsize,
    fatal: PathBuf,
    directory: PathBuf,
    parallel: bool,
    secrets: Vec<String>,
}

/// Owned run supervisor: stages stream redacted output into per-run logs, fatal markers or
/// non-zero exits block subsequent stages, and `finish` writes the completion record.
pub struct PackagingRun {
    state: Arc<RunState>,
    started: Instant,
}

impl PackagingRun {
    /// Allocate a run whose failures never become release completion records.
    pub fn create(
        root: &Path,
        metadata: &serde_json::Value,
        settings: PackagingRunSettings,
    ) -> std::io::Result<Self> {
        std::fs::create_dir_all(root)?;
        let canonical_root = root.canonicalize()?;
        let stamp = now_iso().replace(':', "-");
        let mut directory = canonical_root.join(format!("{stamp}-{}", std::process::id()));
        let mut attempt = 0u32;
        while directory.exists() {
            attempt += 1;
            directory = canonical_root.join(format!("{stamp}-{}-{attempt}", std::process::id()));
        }
        std::fs::create_dir_all(&directory)?;
        let directory = directory.canonicalize()?;
        for name in ["events.jsonl", "stdout.log", "stderr.log"] {
            write_private_new(&directory.join(name), b"")?;
        }
        let mut run_record = serde_json::Map::new();
        run_record.insert(
            "startedAt".to_string(),
            serde_json::Value::String(now_iso()),
        );
        run_record.insert(
            "pid".to_string(),
            serde_json::Value::Number(std::process::id().into()),
        );
        if let serde_json::Value::Object(fields) = metadata {
            for (key, value) in fields {
                run_record.insert(key.clone(), value.clone());
            }
        }
        write_private_new(
            &directory.join("run.json"),
            format!("{}\n", serde_json::Value::Object(run_record)).as_bytes(),
        )?;
        Ok(Self {
            state: Arc::new(RunState {
                failed: AtomicBool::new(false),
                active: AtomicUsize::new(0),
                fatal: directory.join("fatal.json"),
                directory,
                parallel: settings.parallel,
                secrets: settings.secrets,
            }),
            started: Instant::now(),
        })
    }

    pub fn directory(&self) -> &Path {
        &self.state.directory
    }

    fn record(&self, event: &serde_json::Value) {
        let _ = record_packaging_event(&self.state.directory, event);
    }

    /// Run one supervised stage. Sequential supervision is the default; a stage deadline
    /// records timeout independently of exit status and terminates the process tree.
    pub async fn run(
        &self,
        stage: &str,
        executable: &str,
        args: &[&str],
        options: StageOptions,
    ) -> Result<(), String> {
        if self.state.failed.load(Ordering::SeqCst) || self.state.fatal.exists() {
            return Err(format!(
                "desktop package: run is blocked; see {}",
                self.state.directory.display()
            ));
        }
        if self.state.active.load(Ordering::SeqCst) > 0 && !self.state.parallel {
            return Err("desktop package: supervised stages must run sequentially".to_string());
        }
        self.state.active.fetch_add(1, Ordering::SeqCst);
        let result = self.run_stage(stage, executable, args, options).await;
        self.state.active.fetch_sub(1, Ordering::SeqCst);
        result
    }

    async fn run_stage(
        &self,
        stage: &str,
        executable: &str,
        args: &[&str],
        options: StageOptions,
    ) -> Result<(), String> {
        use dsh_prelude::tokio::{self, io::AsyncReadExt, process::Command};
        let stage_id = dsh_prelude::uuid::Uuid::new_v4().to_string();
        let started = Instant::now();
        self.record(
            &serde_json::json!({ "type": "stage-start", "stage": stage, "stageId": stage_id }),
        );
        let mut environment = options.env.clone();
        environment.insert(
            "DSH_DESKTOP_PACKAGING_RUN_DIR".to_string(),
            self.state.directory.to_string_lossy().to_string(),
        );
        let mut command = Command::new(executable);
        command
            .args(args)
            .current_dir(&options.cwd)
            .envs(&environment)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        #[cfg(unix)]
        {
            command.process_group(0);
        }
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(error) => {
                self.state.failed.store(true, Ordering::SeqCst);
                self.record(&serde_json::json!({
                    "type": "stage-end", "stage": stage, "stageId": stage_id,
                    "elapsedMs": started.elapsed().as_secs_f64() * 1000.0,
                    "launchError": true,
                }));
                return Err(format!(
                    "desktop package: {stage} failed; evidence: {} ({error})",
                    self.state.directory.display()
                ));
            }
        };
        let child_pid = child.id();
        self.record(&serde_json::json!({
            "type": "stage-spawn", "stage": stage, "stageId": stage_id, "childPid": child_pid,
        }));

        let mut secrets = self.state.secrets.clone();
        for (name, value) in &options.env {
            if is_secret_environment_name(name) {
                secrets.push(value.clone());
            }
        }
        let fatal_flag = Arc::new(AtomicBool::new(false));
        let mut notification_tail = String::new();
        type BoxedStream = std::pin::Pin<Box<dyn dsh_prelude::tokio::io::AsyncRead + Send>>;
        let stdout: Option<BoxedStream> = child
            .stdout
            .take()
            .map(|stream| Box::pin(stream) as BoxedStream);
        let stderr: Option<BoxedStream> = child
            .stderr
            .take()
            .map(|stream| Box::pin(stream) as BoxedStream);
        let mut stream_tasks = Vec::new();
        for (name, stream) in [("stdout", stdout), ("stderr", stderr)] {
            let Some(mut stream) = stream else { continue };
            let directory = self.state.directory.clone();
            let secrets = secrets.clone();
            let fatal_flag = Arc::clone(&fatal_flag);
            let parallel = self.state.parallel;
            let stage = stage.to_string();
            let stage_id = stage_id.clone();
            stream_tasks.push(tokio::spawn(async move {
                let log_path = directory.join(format!("{name}.log"));
                let write_failure = Arc::new(AtomicBool::new(false));
                {
                    let failure_flag = Arc::clone(&write_failure);
                    let emit_tail = Arc::new(Mutex::new(String::new()));
                    let tail = Arc::clone(&emit_tail);
                    let directory_for_events = directory.clone();
                    let stream_name = name.to_string();
                    let mut redactor = PackagingOutputRedactor::new(&secrets, move |text| {
                        if let Ok(mut file) =
                            std::fs::OpenOptions::new().append(true).open(&log_path)
                        {
                            if file.write_all(text.as_bytes()).is_err() {
                                failure_flag.store(true, Ordering::SeqCst);
                            }
                        }
                        if parallel {
                            let _ = record_packaging_event(
                                &directory_for_events,
                                &serde_json::json!({
                                    "type": "output", "stage": stage.clone(), "stageId": stage_id.clone(),
                                    "stream": stream_name.clone(), "text": text,
                                }),
                            );
                        }
                        if stream_name == "stderr" {
                            eprint!("{text}");
                            let _ = std::io::stderr().flush();
                        } else {
                            print!("{text}");
                            let _ = std::io::stdout().flush();
                        }
                        let mut guard = tail.lock().unwrap();
                        guard.push_str(text);
                        if guard.len() > FATAL_NOTIFICATION.len() * 4 {
                            let keep = FATAL_NOTIFICATION.len() * 4;
                            *guard = guard[guard.len() - keep..].to_string();
                        }
                    });
                    let mut buffer = [0u8; 8192];
                    loop {
                        match stream.read(&mut buffer).await {
                            Ok(0) => break,
                            Ok(read) => redactor.write(&buffer[..read]),
                            Err(_) => {
                                write_failure.store(true, Ordering::SeqCst);
                                break;
                            }
                        }
                    }
                    redactor.end();
                    if emit_tail.lock().unwrap().contains(FATAL_NOTIFICATION) {
                        fatal_flag.store(true, Ordering::SeqCst);
                    }
                }
                write_failure.load(Ordering::SeqCst)
            }));
        }

        let wait = child.wait();
        let timeout = options.timeout_ms;
        let (timed_out, exit) = if let Some(ms) = timeout {
            match tokio::time::timeout(std::time::Duration::from_millis(ms), wait).await {
                Ok(result) => (false, result),
                Err(_) => {
                    let _ = child.kill().await;
                    (true, child.wait().await)
                }
            }
        } else {
            (false, wait.await)
        };
        let mut output_error = false;
        for task in stream_tasks {
            output_error |= task.await.unwrap_or(true);
        }
        if fatal_flag.load(Ordering::SeqCst) || self.state.fatal.exists() {
            fatal_flag.store(true, Ordering::SeqCst);
            if self.state.fatal.exists() {
                self.state.failed.store(true, Ordering::SeqCst);
            }
        }
        let fatal_observed = fatal_flag.load(Ordering::SeqCst) || self.state.fatal.exists();
        let (code, signal) = match &exit {
            Ok(status) => (status.code().unwrap_or(-1), None),
            Err(_) => (-1, Some("error")),
        };
        self.record(&serde_json::json!({
            "type": "stage-end", "stage": stage, "stageId": stage_id,
            "elapsedMs": started.elapsed().as_secs_f64() * 1000.0,
            "code": code, "signal": signal, "timedOut": timed_out,
            "fatalObserved": fatal_observed, "launchError": false, "outputError": output_error,
        }));
        if code != 0 || signal.is_some() || fatal_observed || output_error || timed_out {
            self.state.failed.store(true, Ordering::SeqCst);
            return Err(format!(
                "desktop package: {stage} failed; evidence: {}",
                self.state.directory.display()
            ));
        }
        Ok(())
    }

    /// Write the completion record; must not race active stages.
    pub fn finish(&self, success: bool) -> Result<(), String> {
        if self.state.active.load(Ordering::SeqCst) > 0 {
            return Err("desktop package: cannot finish an active run".to_string());
        }
        let contents =
            std::fs::read_to_string(self.state.directory.join("events.jsonl")).unwrap_or_default();
        let events: Vec<serde_json::Value> = contents
            .lines()
            .filter(|line| !line.trim().is_empty())
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect();
        let stages: Vec<&serde_json::Value> = events
            .iter()
            .filter(|event| event.get("type").and_then(|v| v.as_str()) == Some("stage-end"))
            .collect();
        let proxy = events
            .iter()
            .filter(|event| {
                event.get("type").and_then(|v| v.as_str()) == Some("notarization-proxy")
            })
            .last()
            .and_then(|event| event.get("status").cloned())
            .unwrap_or(serde_json::Value::String("not-used".to_string()));
        let artifacts = events
            .iter()
            .filter(|event| event.get("type").and_then(|v| v.as_str()) == Some("artifacts"))
            .last()
            .and_then(|event| event.get("directory").cloned())
            .unwrap_or(serde_json::Value::Null);
        let result = serde_json::json!({
            "completedAt": now_iso(),
            "elapsedMs": self.started.elapsed().as_secs_f64() * 1000.0,
            "success": success && !self.state.failed.load(Ordering::SeqCst) && !self.state.fatal.exists(),
            "proxy": proxy,
            "artifacts": artifacts,
            "stages": stages,
        });
        write_private_new(
            &self.state.directory.join("result.json"),
            format!("{result}\n").as_bytes(),
        )
        .map_err(|error| error.to_string())
    }
}

fn write_private_new(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(contents)?;
    file.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redactor_removes_secrets_split_across_chunks() {
        let mut out = String::new();
        {
            let secrets = vec!["hunter2".to_string()];
            let mut redactor = PackagingOutputRedactor::new(&secrets, |text| out.push_str(text));
            redactor.write(b"abc hun");
            redactor.write(b"ter2 xyz");
            redactor.end();
        }
        assert_eq!(out, "abc [REDACTED] xyz");
    }

    #[test]
    fn redactor_prefers_longer_overlapping_secrets() {
        let mut out = String::new();
        {
            let secrets = vec!["abc".to_string(), "abcdef".to_string()];
            let mut redactor = PackagingOutputRedactor::new(&secrets, |text| out.push_str(text));
            redactor.write(b"abcdef");
            redactor.end();
        }
        assert_eq!(out, "[REDACTED]");
    }

    #[test]
    fn redactor_keeps_prefix_until_final() {
        let out = Arc::new(Mutex::new(String::new()));
        {
            let secrets = vec!["secret".to_string()];
            let sink = Arc::clone(&out);
            let mut redactor = PackagingOutputRedactor::new(&secrets, move |text| {
                sink.lock().unwrap().push_str(text)
            });
            redactor.write(b"sec");
            assert_eq!(out.lock().unwrap().as_str(), "");
            redactor.write(b"tion");
            redactor.end();
        }
        assert_eq!(out.lock().unwrap().as_str(), "section");
    }

    #[test]
    fn secret_name_detection_matches_oracle() {
        assert!(is_secret_environment_name("CSC_KEY_PASSWORD"));
        assert!(is_secret_environment_name("APPLE_ID"));
        assert!(is_secret_environment_name("DOWNLOAD_PROD_COS_SECRET_KEY"));
        assert!(!is_secret_environment_name("PATH"));
    }
}
