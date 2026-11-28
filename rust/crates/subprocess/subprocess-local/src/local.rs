use dsh_subprocess_subprocess::{
    CancellationToken, ExecutionProvider, OutputChunk, OutputRead, OutputStream, OutputTail,
    ProcessOutcome, ProcessWait, RunningProcess, SpawnSpec, StopReason,
};
use std::io;
use std::process::{ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, Command};
use tokio::sync::broadcast;
use tokio::task::JoinHandle;

const CHUNK_SIZE: usize = 8192;
const EVENT_CAPACITY: usize = 32;

/// An unconfined local provider. Unix stop requests kill the child's process
/// group immediately; other platforms stop the direct child only.
#[derive(Default)]
pub struct LocalExecutionProvider;

impl ExecutionProvider for LocalExecutionProvider {
    fn spawn(&self, spec: SpawnSpec) -> io::Result<Box<dyn RunningProcess>> {
        let runtime = tokio::runtime::Handle::try_current().map_err(io::Error::other)?;
        let killed = CancellationToken::default();
        let stopped = first_stop(&spec.cancellation, &killed, spec.deadline);
        let child = if stopped.is_some() {
            None
        } else {
            let mut command = Command::new(&spec.program);
            command
                .args(&spec.args)
                .current_dir(&spec.cwd)
                .env_clear()
                .envs(&spec.env)
                .stdin(if spec.stdin.is_some() {
                    Stdio::piped()
                } else {
                    Stdio::null()
                })
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true);
            #[cfg(unix)]
            command.process_group(0);
            Some(command.spawn()?)
        };

        let id = child.as_ref().and_then(Child::id);
        let tails = Arc::new(Mutex::new(Tails {
            stdout: OutputTail::new(spec.stdout_limit),
            stderr: OutputTail::new(spec.stderr_limit),
        }));
        let (events, listen) = broadcast::channel(EVENT_CAPACITY);
        let done = runtime.spawn(supervise(
            child,
            spec,
            stopped,
            killed.clone(),
            tails.clone(),
            events,
        ));
        Ok(Box::new(LocalProcess {
            id,
            killed,
            tails,
            listen: Some(listen),
            done,
        }))
    }
}

struct Tails {
    stdout: OutputTail,
    stderr: OutputTail,
}

impl Tails {
    fn get(&mut self, stream: OutputStream) -> &mut OutputTail {
        match stream {
            OutputStream::Stdout => &mut self.stdout,
            OutputStream::Stderr => &mut self.stderr,
        }
    }
}

struct LocalProcess {
    id: Option<u32>,
    killed: CancellationToken,
    tails: Arc<Mutex<Tails>>,
    listen: Option<broadcast::Receiver<OutputChunk>>,
    done: JoinHandle<io::Result<ProcessOutcome>>,
}

impl RunningProcess for LocalProcess {
    fn id(&self) -> Option<u32> {
        self.id
    }

    fn kill(&self) {
        self.killed.cancel();
    }

    fn read_output(&self, stream: OutputStream, offset: u64) -> OutputRead {
        self.tails.lock().unwrap().get(stream).read_from(offset)
    }

    fn take_events(&mut self) -> Option<broadcast::Receiver<OutputChunk>> {
        self.listen.take()
    }

    fn wait(mut self: Box<Self>) -> ProcessWait {
        Box::pin(async move { (&mut self.done).await.map_err(io::Error::other)? })
    }
}

impl Drop for LocalProcess {
    fn drop(&mut self) {
        self.kill();
    }
}

fn first_stop(
    cancellation: &CancellationToken,
    killed: &CancellationToken,
    deadline: Option<Instant>,
) -> Option<StopReason> {
    [
        (cancellation.cancelled_at(), StopReason::Cancelled),
        (killed.cancelled_at(), StopReason::Killed),
        (
            deadline.filter(|time| *time <= Instant::now()),
            StopReason::TimedOut,
        ),
    ]
    .into_iter()
    .filter_map(|(time, reason)| Some((time?, reason)))
    .min_by_key(|(time, _)| *time)
    .map(|(_, reason)| reason)
}

async fn sleep_until(deadline: Option<Instant>) {
    match deadline {
        Some(time) => tokio::time::sleep_until(time.into()).await,
        None => std::future::pending().await,
    }
}

async fn stop_requested(spec: &SpawnSpec, killed: &CancellationToken) -> StopReason {
    tokio::select! {
        _ = spec.cancellation.cancelled() => {}
        _ = killed.cancelled() => {}
        _ = sleep_until(spec.deadline) => {}
    }
    first_stop(&spec.cancellation, killed, spec.deadline).expect("a stop was observed")
}

fn stop_child(child: &mut Child) -> io::Result<()> {
    #[cfg(unix)]
    if let Some(group) = child
        .id()
        .and_then(|id| rustix::process::Pid::from_raw(id as i32))
    {
        use rustix::io::Errno;
        use rustix::process::{Signal, kill_process_group};
        match kill_process_group(group, Signal::KILL) {
            Ok(()) => return Ok(()),
            Err(Errno::SRCH) => {}
            Err(error) => return Err(error.into()),
        }
    }
    child.start_kill()
}

fn drain_deadline(grace: Duration) -> io::Result<Instant> {
    Instant::now().checked_add(grace).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "output drain deadline overflow",
        )
    })
}

async fn read(pipe: &mut (impl AsyncRead + Unpin), chunk: &mut [u8]) -> io::Result<usize> {
    loop {
        match pipe.read(chunk).await {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            result => return result,
        }
    }
}

fn emit(
    tails: &Mutex<Tails>,
    events: &broadcast::Sender<OutputChunk>,
    stream: OutputStream,
    bytes: &[u8],
) {
    let offset = tails.lock().unwrap().get(stream).push(bytes);
    if events.receiver_count() > 0 {
        let _ = events.send(OutputChunk {
            stream,
            offset,
            bytes: bytes.to_vec(),
        });
    }
}

async fn supervise(
    child: Option<Child>,
    mut spec: SpawnSpec,
    stopped: Option<StopReason>,
    killed: CancellationToken,
    tails: Arc<Mutex<Tails>>,
    events: broadcast::Sender<OutputChunk>,
) -> io::Result<ProcessOutcome> {
    let mut outcome = ProcessOutcome {
        stopped,
        ..Default::default()
    };
    if let Some(mut child) = child {
        let stdin = child.stdin.take();
        let input = spec.stdin.take();
        let write = async move {
            if let (Some(mut stdin), Some(input)) = (stdin, input) {
                match stdin.write_all(&input).await {
                    Err(error) if error.kind() != io::ErrorKind::BrokenPipe => return Err(error),
                    _ => {}
                }
            }
            Ok(())
        };
        tokio::pin!(write);
        let mut input_pending = true;
        let mut stdout = child.stdout.take().expect("piped stdout");
        let mut stderr = child.stderr.take().expect("piped stderr");
        let mut stdout_chunk = [0; CHUNK_SIZE];
        let mut stderr_chunk = [0; CHUNK_SIZE];
        let mut stdout_open = true;
        let mut stderr_open = true;
        let mut status = None::<ExitStatus>;
        let mut drain_at = None;
        let mut pipe_failure = None;
        while status.is_none() || stdout_open || stderr_open {
            tokio::select! {
                result = child.wait(), if status.is_none() => {
                    status = Some(result?);
                    drain_at = Some(drain_deadline(spec.drain_grace)?);
                }
                reason = stop_requested(&spec, &killed), if status.is_none() && outcome.stopped.is_none() && pipe_failure.is_none() => {
                    if let Some(exited) = child.try_wait()? {
                        status = Some(exited);
                        drain_at = Some(drain_deadline(spec.drain_grace)?);
                    } else {
                        outcome.stopped = Some(reason);
                        stop_child(&mut child)?;
                    }
                }
                _ = sleep_until(drain_at), if status.is_some() => {
                    outcome.drain_expired = stdout_open || stderr_open;
                    break;
                }
                result = &mut write, if status.is_none() && input_pending => {
                    input_pending = false;
                    if let Err(error) = result {
                        pipe_failure.get_or_insert(error);
                        stop_child(&mut child)?;
                    }
                }
                result = read(&mut stdout, &mut stdout_chunk), if stdout_open => match result {
                    Ok(0) => stdout_open = false,
                    Ok(n) => emit(&tails, &events, OutputStream::Stdout, &stdout_chunk[..n]),
                    Err(error) => {
                        stdout_open = false;
                        pipe_failure.get_or_insert(error);
                        if status.is_none() { stop_child(&mut child)?; }
                    },
                },
                result = read(&mut stderr, &mut stderr_chunk), if stderr_open => match result {
                    Ok(0) => stderr_open = false,
                    Ok(n) => emit(&tails, &events, OutputStream::Stderr, &stderr_chunk[..n]),
                    Err(error) => {
                        stderr_open = false;
                        pipe_failure.get_or_insert(error);
                        if status.is_none() { stop_child(&mut child)?; }
                    },
                },
            }
        }
        if let Some(error) = pipe_failure {
            return Err(error);
        }
        let status = status.expect("child reaped before returning");
        outcome.exit_code = status.code();
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            outcome.signal = status.signal();
        }
    }
    let tails = tails.lock().unwrap();
    outcome.stdout = tails.stdout.read_from(0);
    outcome.stderr = tails.stderr.read_from(0);
    Ok(outcome)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::time::Duration;

    fn command(script: &str) -> SpawnSpec {
        SpawnSpec {
            program: "/bin/sh".into(),
            args: vec!["-c".into(), script.into()],
            cwd: std::env::current_dir().unwrap(),
            env: Default::default(),
            stdin: None,
            stdout_limit: 4,
            stderr_limit: 16,
            drain_grace: Duration::from_secs(1),
            cancellation: CancellationToken::default(),
            deadline: None,
        }
    }

    #[tokio::test]
    async fn streams_both_pipes_and_reports_nonzero_exit_with_exact_tail() {
        let mut spec = command("read -r text; printf '%s' \"$text\"; printf 'err' >&2; exit 7");
        spec.stdin = Some(b"abcdef\n".to_vec());
        let mut handle = LocalExecutionProvider.spawn(spec).unwrap();
        let mut events = handle.take_events().unwrap();
        let result = handle.wait().await.unwrap();
        let mut out = Vec::new();
        let mut err = Vec::new();
        while let Ok(event) = events.recv().await {
            let stream = match event.stream {
                OutputStream::Stdout => &mut out,
                OutputStream::Stderr => &mut err,
            };
            assert_eq!(event.offset, stream.len() as u64);
            stream.extend(event.bytes);
        }
        assert_eq!(out, b"abcdef");
        assert_eq!(err, b"err");
        assert_eq!(result.exit_code, Some(7));
        assert_eq!(result.stdout.bytes, b"cdef");
        assert!(result.stdout.lossy);
        assert_eq!(result.stderr.bytes, b"err");
        assert!(!result.stderr.lossy);
    }

    #[tokio::test]
    async fn cancellation_stops_a_running_process_group() {
        let spec = command("(printf ready; exec /bin/sleep 60) & wait");
        let cancellation = spec.cancellation.clone();
        let mut handle = LocalExecutionProvider.spawn(spec).unwrap();
        let mut events = handle.take_events().unwrap();
        let ready = tokio::time::timeout(Duration::from_secs(5), events.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(ready.stream, OutputStream::Stdout);
        cancellation.cancel();
        let result = tokio::time::timeout(Duration::from_secs(5), handle.wait())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(result.stopped, Some(StopReason::Cancelled));
        assert_eq!(result.signal, Some(9));
        assert!(!result.drain_expired);
    }

    #[tokio::test]
    async fn expired_deadline_does_not_attempt_spawn_and_preserves_first_stop() {
        let mut spec = command("");
        spec.program = "/nonexistent-dsh-test-executable".into();
        spec.deadline = Some(Instant::now() - Duration::from_secs(1));
        spec.cancellation.cancel();
        let handle = LocalExecutionProvider.spawn(spec).unwrap();
        assert_eq!(handle.id(), None);
        assert_eq!(
            handle.wait().await.unwrap().stopped,
            Some(StopReason::TimedOut)
        );
    }
}
