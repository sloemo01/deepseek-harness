pub mod service;
pub mod types;
pub mod values;

#[cfg(test)]
mod contract_tests;

pub use service::*;
pub use types::*;
pub use values::*;

use dsh_fs_fs::units::u113a::tool_facade::CancellationToken;
use dsh_prelude::async_trait;
use serde_json::Value;
use std::{
    collections::BTreeSet,
    num::NonZeroUsize,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::sync::Mutex;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    Exception,
    Timeout,
    Abort,
    WorkerExit,
    InvalidOutput,
    OutputLimit,
    Protocol,
    SandboxUnavailable,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Failure {
    pub kind: FailureKind,
    pub message: String,
}

impl Failure {
    pub fn new(kind: FailureKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}

#[derive(Default)]
pub struct Output {
    pub logs: Vec<String>,
    pub output_truncated: bool,
    pub value: Option<Value>,
    pub error: Option<Failure>,
}

pub struct Program {
    pub code: String,
    pub cwd: PathBuf,
    pub timeout: Option<Duration>,
    pub state_owner: Option<String>,
    pub sandbox_policy: Option<String>,
    pub discard_completion: bool,
}

pub struct RunRequest {
    pub program: Program,
    pub root_call_id: String,
    pub call_id: String,
    pub allowed_tools: BTreeSet<String>,
    pub cancellation: CancellationToken,
}

#[derive(Debug, PartialEq)]
pub struct NestedCall {
    pub root_call_id: String,
    pub parent_call_id: String,
    pub call_id: String,
    pub name: String,
    pub arguments: Value,
}

#[async_trait]
pub trait ToolDispatcher: Send + Sync {
    async fn dispatch(
        &self,
        call: NestedCall,
        cancellation: &CancellationToken,
    ) -> Result<Value, Failure>;
}

#[async_trait]
pub trait NodeBridge: Send + Sync {
    async fn run(
        &self,
        program: Program,
        bindings: Arc<Bindings>,
        max_output_bytes: NonZeroUsize,
        cancellation: &CancellationToken,
    ) -> Output;
    async fn release(&self, state_owner: &str) -> Result<(), Failure>;
}

pub struct Bindings {
    tools: Arc<dyn ToolDispatcher>,
    root_call_id: String,
    parent_call_id: String,
    allowed_tools: BTreeSet<String>,
    cancellation: CancellationToken,
    max_calls: usize,
    attempts: AtomicUsize,
    dispatch: Mutex<()>,
}

impl Bindings {
    pub fn allowed_tools(&self) -> &BTreeSet<String> {
        &self.allowed_tools
    }

    pub async fn call(&self, name: &str, arguments: Value) -> Result<Value, Failure> {
        check_active(&self.cancellation)?;
        let index = self.attempts.fetch_add(1, Ordering::Relaxed) + 1;
        if index > self.max_calls {
            self.cancellation.cancel();
            return Err(Failure::new(
                FailureKind::OutputLimit,
                format!(
                    "run_code exceeded the limit of {} nested tool calls",
                    self.max_calls
                ),
            ));
        }
        if !self.allowed_tools.contains(name) || !arguments.is_object() {
            return Err(Failure::new(
                FailureKind::InvalidOutput,
                format!("Invalid nested tool call: {name}"),
            ));
        }
        let _guard = self.dispatch.lock().await;
        check_active(&self.cancellation)?;
        self.tools
            .dispatch(
                NestedCall {
                    root_call_id: self.root_call_id.clone(),
                    parent_call_id: self.parent_call_id.clone(),
                    call_id: format!("{}:ptc:{index}", self.parent_call_id),
                    name: name.into(),
                    arguments,
                },
                &self.cancellation,
            )
            .await
    }
}

pub struct Runtime {
    bridge: Arc<dyn NodeBridge>,
    tools: Arc<dyn ToolDispatcher>,
    max_calls: NonZeroUsize,
    max_output_bytes: NonZeroUsize,
}

impl Runtime {
    pub fn new(
        bridge: Arc<dyn NodeBridge>,
        tools: Arc<dyn ToolDispatcher>,
        max_calls: NonZeroUsize,
        max_output_bytes: NonZeroUsize,
    ) -> Self {
        Self {
            bridge,
            tools,
            max_calls,
            max_output_bytes,
        }
    }

    pub async fn run_code(&self, request: RunRequest) -> Result<Output, Failure> {
        if !request.program.cwd.is_absolute()
            || request
                .program
                .timeout
                .is_some_and(|budget| budget.is_zero())
        {
            return Err(Failure::new(
                FailureKind::Protocol,
                "run_code requires an absolute working directory and a positive timeout",
            ));
        }
        if request.cancellation.is_cancelled() {
            return Ok(Output {
                error: Some(aborted()),
                ..Output::default()
            });
        }
        let budget = request.program.timeout;
        let discard = request.program.discard_completion;
        let cancellation = request.cancellation.child_token();
        let _cancel_on_drop = cancellation.clone().drop_guard();
        let bindings = Arc::new(Bindings {
            tools: self.tools.clone(),
            root_call_id: request.root_call_id,
            parent_call_id: request.call_id,
            allowed_tools: request.allowed_tools,
            cancellation: cancellation.clone(),
            max_calls: self.max_calls.get(),
            attempts: AtomicUsize::new(0),
            dispatch: Mutex::new(()),
        });
        let run = self.bridge.run(
            request.program,
            bindings.clone(),
            self.max_output_bytes,
            &cancellation,
        );
        tokio::pin!(run);
        let expiry = async {
            match budget {
                Some(budget) => tokio::time::sleep(budget).await,
                None => std::future::pending::<()>().await,
            }
        };
        let (mut output, cutoff) = tokio::select! {
            biased;
            () = request.cancellation.cancelled() => {
                cancellation.cancel();
                (run.await, Some(aborted()))
            },
            () = expiry => {
                cancellation.cancel();
                (run.await, Some(Failure::new(FailureKind::Timeout, "program timed out")))
            },
            output = &mut run => (output, None),
        };
        cancellation.cancel();
        let _settled = bindings.dispatch.lock().await;
        if let Some(failure) = cutoff {
            output.error = Some(failure);
        } else if bindings.attempts.load(Ordering::Relaxed) > self.max_calls.get() {
            output.error = Some(Failure::new(
                FailureKind::OutputLimit,
                format!(
                    "run_code exceeded the limit of {} nested tool calls",
                    self.max_calls
                ),
            ));
        }
        if discard || output.error.is_some() {
            output.value = None;
        }
        limit_output(&mut output, self.max_output_bytes.get());
        Ok(output)
    }

    pub async fn release(&self, state_owner: &str) -> Result<(), Failure> {
        self.bridge.release(state_owner).await
    }
}

fn check_active(token: &CancellationToken) -> Result<(), Failure> {
    if token.is_cancelled() {
        Err(aborted())
    } else {
        Ok(())
    }
}
fn aborted() -> Failure {
    Failure::new(FailureKind::Abort, "tool call aborted")
}

fn limit_output(output: &mut Output, max: usize) {
    let mut left = max;
    if let Some(error) = &mut output.error {
        output.output_truncated |= clip(&mut error.message, &mut left);
    }
    if let Some(value) = &output.value {
        let bytes = serde_json::to_vec(value)
            .expect("JSON value is serializable")
            .len();
        if bytes > left {
            output.value = None;
            let mut error = Failure::new(
                FailureKind::OutputLimit,
                format!("completion value exceeded {max} bytes"),
            );
            clip(&mut error.message, &mut left);
            output.error = Some(error);
            output.output_truncated = true;
        } else {
            left -= bytes;
        }
    }
    output.logs.retain_mut(|text| {
        if text.is_empty() {
            return false;
        }
        if clip(text, &mut left) {
            output.output_truncated = true;
            left = 0;
        }
        !text.is_empty()
    });
}

fn clip(text: &mut String, left: &mut usize) -> bool {
    let exceeded = text.len() > *left;
    if exceeded {
        text.truncate(text.floor_char_boundary(*left));
    }
    *left -= text.len();
    exceeded
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Mutex as SyncMutex;

    #[derive(Default)]
    struct Recorder(SyncMutex<Vec<NestedCall>>);

    #[async_trait]
    impl ToolDispatcher for Recorder {
        async fn dispatch(
            &self,
            call: NestedCall,
            _: &CancellationToken,
        ) -> Result<Value, Failure> {
            self.0.lock().unwrap().push(call);
            Ok(Value::Null)
        }
    }

    struct Fixture;

    #[async_trait]
    impl NodeBridge for Fixture {
        async fn run(
            &self,
            program: Program,
            bindings: Arc<Bindings>,
            _: NonZeroUsize,
            token: &CancellationToken,
        ) -> Output {
            match program.code.as_str() {
                "nested" => {
                    assert!(bindings.call("not-allowed", json!({})).await.is_err());
                    bindings.call("read", json!({"path":"file"})).await.unwrap();
                    Output {
                        logs: vec!["abc".into(), "🦀!".into(), "late".into()],
                        ..Output::default()
                    }
                }
                "wait" => {
                    token.cancelled().await;
                    Output::default()
                }
                _ => Output::default(),
            }
        }
        async fn release(&self, _: &str) -> Result<(), Failure> {
            Ok(())
        }
    }

    fn request(code: &str) -> RunRequest {
        RunRequest {
            program: Program {
                code: code.into(),
                cwd: std::env::current_dir().unwrap(),
                timeout: None,
                state_owner: None,
                sandbox_policy: None,
                discard_completion: true,
            },
            root_call_id: "root".into(),
            call_id: "parent".into(),
            allowed_tools: BTreeSet::from(["read".into()]),
            cancellation: CancellationToken::new(),
        }
    }

    #[tokio::test]
    async fn authorizes_nested_calls_preserves_relationships_and_clips_fragments() {
        let tools = Arc::new(Recorder::default());
        let rt = Runtime::new(
            Arc::new(Fixture),
            tools.clone(),
            NonZeroUsize::new(3).unwrap(),
            NonZeroUsize::new(4).unwrap(),
        );
        let empty = rt.run_code(request("")).await.unwrap();
        assert!(empty.logs.is_empty());
        let output = rt.run_code(request("nested")).await.unwrap();
        assert_eq!(output.logs, ["abc"]);
        assert!(output.output_truncated);
        assert!(output.error.is_none());
        assert_eq!(
            *tools.0.lock().unwrap(),
            [NestedCall {
                root_call_id: "root".into(),
                parent_call_id: "parent".into(),
                call_id: "parent:ptc:2".into(),
                name: "read".into(),
                arguments: json!({"path":"file"})
            }]
        );
    }

    #[tokio::test]
    async fn deadlines_settle_the_bridge_and_keep_timeout_distinct_from_abort() {
        let rt = Runtime::new(
            Arc::new(Fixture),
            Arc::new(Recorder::default()),
            NonZeroUsize::MIN,
            NonZeroUsize::new(100).unwrap(),
        );
        let mut call = request("wait");
        call.program.timeout = Some(Duration::from_millis(1));
        let output = rt.run_code(call).await.unwrap();
        assert_eq!(output.error.unwrap().kind, FailureKind::Timeout);
        let call = request("wait");
        call.cancellation.cancel();
        let output = rt.run_code(call).await.unwrap();
        assert_eq!(output.error.unwrap().kind, FailureKind::Abort);
    }
}
