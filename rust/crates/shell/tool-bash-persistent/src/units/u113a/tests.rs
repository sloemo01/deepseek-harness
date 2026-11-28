use super::*;
use dsh_terminal_terminal::units::u114b::{
    Backend, BackendSession, CancellationToken, ReadResult, SendOperation, SendRead, SendResult,
    Signal, SpawnSpec,
};
use std::sync::{
    Arc, Mutex as StdMutex,
    atomic::{AtomicUsize, Ordering},
};

#[derive(Default)]
struct Fixture {
    launches: AtomicUsize,
    writes: StdMutex<Vec<String>>,
    output: StdMutex<String>,
}
struct FixtureBackend(Arc<Fixture>);
#[async_trait]
impl Backend for FixtureBackend {
    fn kind(&self) -> &str {
        "shell"
    }
    async fn spawn(
        &self,
        _: SpawnSpec,
        _: &CancellationToken,
    ) -> Result<Arc<dyn BackendSession>, TerminalError> {
        self.0.launches.fetch_add(1, Ordering::Relaxed);
        Ok(self.0.clone())
    }
}
#[async_trait]
impl BackendSession for Fixture {
    fn motd(&self) -> &str {
        ""
    }
    fn pid(&self) -> Option<u32> {
        None
    }
    fn start_send(&self, request: SendRequest) -> Result<Arc<dyn SendOperation>, TerminalError> {
        assert!(request.submit);
        self.writes.lock().unwrap().push(request.text.clone());
        let mut done = CancellationToken::new();
        if let Some((_, markers)) = request.text.split_once("$'__DSH_PERSISTENT_BASH_START_") {
            let nonce = markers.split("__'").next().unwrap();
            *self.output.lock().unwrap() = format!(
                "__DSH_PERSISTENT_BASH_START_{nonce}__\nhello\n__DSH_PERSISTENT_BASH_END_{nonce}:0\n"
            );
        }
        if request.text.contains("wait forever") {
            done = request.cancellation;
        } else {
            done.cancel();
        }
        Ok(Arc::new(Recorded(done)))
    }
    fn read(&self, _: ReadRequest) -> ReadResult {
        ReadResult {
            text: self.output.lock().unwrap().clone(),
            total_lines: 3,
            line_begin: 0,
            line_end: 3,
            truncated: false,
        }
    }
    async fn signal(&self, _: Signal) -> Result<u32, TerminalError> {
        Ok(42)
    }
    fn status(&self) -> Status {
        Status::Running
    }
    async fn close(&self, _: &str) -> Result<(), TerminalError> {
        Ok(())
    }
}
struct Recorded(CancellationToken);
#[async_trait]
impl SendOperation for Recorded {
    async fn done(&self) -> Result<SendResult, TerminalError> {
        self.0.cancelled().await;
        Ok(SendResult {
            viewport: String::new(),
            truncated: false,
            wait_reason: WaitReason::StdinRead,
            session_status: Status::Running,
        })
    }
    fn read_output(&self) -> SendRead {
        SendRead::default()
    }
    fn cancel(&self) -> bool {
        self.0.cancel();
        true
    }
}

#[tokio::test]
async fn reuses_a_shell_and_resets_it_on_timeout() {
    let terminals = TerminalService::default();
    let owner = OwnerId("agent".into());
    terminals.register_owner(owner.clone()).unwrap();
    let fixture = Arc::new(Fixture::default());
    let _registration = terminals
        .register_backend(Arc::new(FixtureBackend(fixture.clone())))
        .ok()
        .unwrap();
    let tool = PersistentBash::new(
        terminals.clone(),
        owner.clone(),
        BashOptions {
            timeout: Duration::from_millis(150),
            ..BashOptions::default()
        },
    )
    .unwrap();
    let context = ToolContext {
        cwd: Default::default(),
        cancellation: CancellationToken::new(),
    };
    assert_eq!(
        tool.execute(json!({"command":"  "}), &context)
            .await
            .unwrap_err()
            .code,
        "INVALID_ARGS"
    );
    for command in ["printf hello", "printf 'quote'\ntrue"] {
        assert_eq!(
            tool.execute(json!({"command":command}), &context)
                .await
                .unwrap(),
            "hello\n[Command finished with exit code 0]"
        );
    }
    assert_eq!(fixture.launches.load(Ordering::Relaxed), 1);
    assert_eq!(fixture.writes.lock().unwrap()[0], "stty -echo; set +H");
    assert!(!fixture.writes.lock().unwrap()[2].contains('\n'));
    let result = tool
        .execute(json!({"command":"wait forever"}), &context)
        .await
        .unwrap();
    assert!(result.as_str().unwrap().ends_with(RESET));
    assert!(!terminals.has_owner_activity(&owner));
    tool.execute(json!({"command":"printf hello"}), &context)
        .await
        .unwrap();
    assert_eq!(fixture.launches.load(Ordering::Relaxed), 2);
    tool.dispose().await.unwrap();
}
