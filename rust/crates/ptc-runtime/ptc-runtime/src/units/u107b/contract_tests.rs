//! Behavioral tests translated from `tests/reserved.spec.ts` and
//! `tests/service.spec.ts`, plus serde representation checks for the vocabulary.

use super::*;
use dsh_prelude::async_trait;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex as SyncMutex};

fn attachment() -> ImageAttachmentRef {
    ImageAttachmentRef {
        attachment_id: AttachmentId::new("sha256:selected"),
        media_type: ImageMediaType::Png,
        bytes: 64,
        width: 8,
        height: 4,
        name: None,
        original_dimensions: None,
    }
}

#[test]
fn reserved_sets_retain_source_order_and_membership() {
    assert_eq!(
        RESERVED_BINDING_GLOBALS.iter().collect::<Vec<_>>(),
        ["console", "inspect", "Image"]
    );
    assert_eq!(
        RESERVED_ERROR_MEMBERS.iter().collect::<Vec<_>>(),
        ["name", "message", "stack"]
    );
    for name in ["function", "class", "await", "eval", "arguments"] {
        assert!(RESERVED_BINDING_WORDS.contains(name), "{name}");
    }
    for name in ["tools", "lambda", "nonlocal", "type", "_"] {
        assert!(!RESERVED_BINDING_WORDS.contains(name), "{name}");
    }
}

#[test]
fn result_and_output_use_exact_wire_field_names_and_preserve_null_completion() {
    let output = PtcOutput::Image {
        attachment: attachment(),
    };
    assert_eq!(
        serde_json::to_value(&output).unwrap(),
        json!({
            "type": "image",
            "attachment": {
                "attachmentId": "sha256:selected",
                "mediaType": "image/png",
                "bytes": 64,
                "width": 8,
                "height": 4
            }
        })
    );

    let result = PtcRunResult {
        sandbox: Some(PtcRunSandbox {
            mode: SandboxMode::WorkspaceWrite,
            denied: false,
            enforcement: Some(SandboxEnforcement::Partial),
        }),
        value: Some(Value::Null),
        output: vec![PtcOutput::Text {
            text: "boom".into(),
        }],
        output_truncated: Some(true),
        error: Some(PtcRunFailure {
            kind: PtcRunFailureKind::WorkerExit,
            message: "boom".into(),
        }),
    };
    let wire = serde_json::to_value(&result).unwrap();
    assert_eq!(wire["value"], Value::Null);
    assert_eq!(wire["outputTruncated"], true);
    assert_eq!(wire["error"]["kind"], "worker-exit");
    assert_eq!(wire["sandbox"]["mode"], "workspace-write");
    assert_eq!(wire["sandbox"]["enforcement"], "partial");

    let decoded: PtcRunResult = serde_json::from_value(json!({"output": []})).unwrap();
    assert_eq!(decoded.value, None);
    let decoded: PtcRunResult =
        serde_json::from_value(json!({"output": [], "value": null})).unwrap();
    assert_eq!(decoded.value, Some(Value::Null));
}

#[test]
fn timeout_request_representation_distinguishes_omission_null_and_number() {
    assert_eq!(PtcTimeoutMs::default(), PtcTimeoutMs::ProviderDefault);
    assert_eq!(
        serde_json::from_str::<PtcTimeoutMs>("null").unwrap(),
        PtcTimeoutMs::NoDeadline
    );
    assert_eq!(
        serde_json::from_str::<PtcTimeoutMs>("12.5").unwrap(),
        PtcTimeoutMs::Budget(12.5)
    );
    assert_eq!(
        PtcTimeoutMs::ProviderDefault.or_provider_default(30.0),
        Some(30.0)
    );
    assert_eq!(PtcTimeoutMs::NoDeadline.or_provider_default(30.0), None);
    assert_eq!(
        PtcTimeoutMs::Budget(2.0).or_provider_default(30.0),
        Some(2.0)
    );
}

#[test]
fn state_owner_identity_is_handle_identity_not_payload_equality() {
    let owner = PtcStateOwner::new(String::from("same"));
    let clone = owner.clone();
    let distinct = PtcStateOwner::new(String::from("same"));
    assert_eq!(owner, clone);
    assert_ne!(owner, distinct);
    assert_eq!(owner.downcast_ref::<String>().unwrap(), "same");
}

#[test]
fn object_map_uses_javascript_enumeration_order_and_replacement_position() {
    let mut map = JavaScriptObjectMap::new();
    map.insert("constructor".to_owned(), 1);
    map.insert("__proto__".to_owned(), 2);
    map.insert("constructor".to_owned(), 3);
    assert_eq!(
        map.keys().map(String::as_str).collect::<Vec<_>>(),
        ["constructor", "__proto__"]
    );
    assert_eq!(map.get("constructor"), Some(&3));
    assert_eq!(map.len(), 2);

    let mut keys = JavaScriptObjectMap::new();
    for key in [
        "2",
        "a",
        "1",
        "01",
        "0",
        "4294967294",
        "4294967295",
        "-0",
        "+1",
    ] {
        keys.insert(key, 0);
    }
    assert_eq!(
        keys.keys().map(String::as_str).collect::<Vec<_>>(),
        [
            "0",
            "1",
            "2",
            "4294967294",
            "a",
            "01",
            "4294967295",
            "-0",
            "+1"
        ]
    );
}

#[test]
fn image_and_inspectable_values_retain_host_identity_and_inspection_text() {
    let mut values = JavaScriptObjectMap::new();
    values.insert(
        "shot".to_owned(),
        PtcBindingValue::Image(PtcImage::new("/images/selected.png", attachment())),
    );
    let inspectable = PtcInspectableValue::object(values, "selected screenshot");
    assert_eq!(inspectable.text(), "selected screenshot");

    let outcome = PtcBindingOutcome::from(inspectable);
    assert_eq!(outcome.inspection_text(), Some("selected screenshot"));
    let program_value = outcome.program_value();
    assert!(!program_value.is_lossless_json());
    let PtcBindingValue::Object(entries) = program_value else {
        panic!("inspectable object must remain an object")
    };
    assert!(matches!(
        entries.get(&"shot".to_owned()),
        Some(PtcBindingValue::Image(image)) if image.path() == "/images/selected.png"
    ));
}

#[tokio::test]
async fn abort_signal_exposes_first_reason_synchronous_bit_and_async_wait() {
    let controller = PtcAbortController::new();
    let signal = controller.signal();
    assert!(!signal.is_aborted());
    controller.abort_with_reason("first");
    controller.abort_with_reason("second");
    assert!(signal.is_aborted());
    assert_eq!(signal.reason().as_deref(), Some("first"));
    signal.aborted().await;

    let defaulted = PtcAbortController::new();
    let signal = defaulted.signal();
    defaulted.abort();
    assert_eq!(
        signal.reason().as_deref(),
        Some("AbortError: This operation was aborted")
    );
}

#[tokio::test]
async fn binding_function_is_async_and_preserves_arguments_and_rejection_text() {
    let function = PtcBindingFunction::new(|args| async move {
        if args == json!({"from":"test"}) {
            Ok(PtcBindingOutcome::from(Value::Null))
        } else {
            Err("TypeError: bad arguments".to_owned())
        }
    });
    assert_eq!(
        function
            .call(json!({"from":"test"}))
            .await
            .unwrap()
            .program_value(),
        PtcBindingValue::Null
    );
    assert_eq!(
        function.call(json!({})).await.unwrap_err(),
        "TypeError: bad arguments"
    );
}

struct StubRuntime {
    requests: SyncMutex<Vec<String>>,
}

#[async_trait]
impl PtcRuntime for StubRuntime {
    fn language(&self) -> &str {
        "typescript"
    }

    fn isolation(&self) -> &str {
        "in-process-stub"
    }

    fn resolve(&self, request: PtcRunRequest) -> Result<PtcRunSpec, PtcRuntimeError> {
        let timeout_ms = request.timeout_ms.or_provider_default(120_000.0);
        let cwd = request.cwd.clone().unwrap_or_else(|| {
            std::env::current_dir()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        });
        Ok(PtcRunSpec::resolve(request, cwd, timeout_ms))
    }

    async fn run(&self, spec: PtcRunSpec) -> Result<PtcRunResult, PtcRuntimeError> {
        self.requests.lock().unwrap().push(spec.program.clone());
        if spec
            .signal
            .as_ref()
            .is_some_and(PtcAbortSignal::is_cancelled)
        {
            return Ok(PtcRunResult {
                error: Some(PtcRunFailure {
                    kind: PtcRunFailureKind::Abort,
                    message: spec
                        .signal
                        .as_ref()
                        .and_then(PtcAbortSignal::reason)
                        .unwrap_or_default(),
                }),
                ..PtcRunResult::output_only(vec![])
            });
        }
        for namespace in &spec.bindings {
            for entry in namespace.functions.iter() {
                entry.1.call(json!({"from":"stub"})).await.unwrap();
            }
        }
        Ok(PtcRunResult::output_only(vec![]))
    }
}

#[tokio::test]
async fn runtime_defaults_resolution_and_binding_invocation_match_service_contract() {
    let runtime = StubRuntime {
        requests: SyncMutex::new(vec![]),
    };
    assert_eq!(runtime.language(), "typescript");
    assert_eq!(runtime.isolation(), "in-process-stub");
    assert_eq!(runtime.program_format(), PtcProgramFormat::FunctionBody);
    assert!(!runtime.retains_state());
    assert_eq!(runtime.execution_instructions(), "");
    assert_eq!(runtime.sandbox_mode(), None);
    assert_eq!(runtime.timeout(), None);
    runtime.release(&PtcStateOwner::anonymous()).await.unwrap();
    let registration_error = match runtime.register_environment_initializer(String::new()) {
        Ok(_) => panic!("unsupported provider must reject environment initialization"),
        Err(error) => error,
    };
    assert_eq!(
        registration_error.message(),
        "PTC runtime: environment initialization is unsupported"
    );

    let calls = Arc::new(SyncMutex::new(vec![]));
    let observed = calls.clone();
    let probe = PtcBindingFunction::new(move |args| {
        let observed = observed.clone();
        async move {
            observed.lock().unwrap().push(args);
            Ok(PtcBindingOutcome::from(Value::Null))
        }
    });
    let mut functions = JavaScriptObjectMap::new();
    functions.insert("probe".to_owned(), probe);
    let spec = runtime
        .resolve(PtcRunRequest {
            program: "return 1".into(),
            discard_completion: None,
            state_owner: None,
            bindings: vec![PtcBindingNamespace {
                global: "tools".into(),
                functions,
                error_class: None,
            }],
            cwd: None,
            timeout_ms: PtcTimeoutMs::ProviderDefault,
            sandbox_policy: None,
            signal: None,
        })
        .unwrap();
    assert_eq!(spec.timeout_ms, Some(120_000.0));
    let result = runtime.run(spec).await.unwrap();
    assert_eq!(result, PtcRunResult::output_only(vec![]));
    assert_eq!(*calls.lock().unwrap(), vec![json!({"from":"stub"})]);
    assert_eq!(runtime.requests.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn pre_aborted_signal_is_reported_as_result_error_not_run_rejection() {
    let runtime = StubRuntime {
        requests: SyncMutex::new(vec![]),
    };
    let controller = PtcAbortController::new();
    let signal = controller.signal();
    controller.abort_with_reason("cancelled");
    let spec = runtime
        .resolve(PtcRunRequest {
            program: "return 1".into(),
            discard_completion: None,
            state_owner: None,
            bindings: vec![],
            cwd: Some("/".into()),
            timeout_ms: PtcTimeoutMs::NoDeadline,
            sandbox_policy: None,
            signal: Some(signal),
        })
        .unwrap();
    assert_eq!(spec.timeout_ms, None);
    let result = runtime.run(spec).await.unwrap();
    assert_eq!(result.error.unwrap().kind, PtcRunFailureKind::Abort);
}

#[test]
fn runtime_error_exposes_exact_code_name_message_and_cause() {
    assert_eq!(
        PTC_RUNTIME_ERROR_CODES,
        [
            "PTC_RUNTIME_UNAVAILABLE",
            "PTC_RUNTIME_CONFLICT",
            "PTC_RUNTIME_INVALID_ARGUMENT"
        ]
    );
    let error = PtcRuntimeError::with_cause(
        "invalid input",
        PtcRuntimeErrorCode::InvalidArgument,
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "cause"),
    );
    assert_eq!(error.name(), "PtcRuntimeError");
    assert_eq!(error.code(), PtcRuntimeErrorCode::InvalidArgument);
    assert_eq!(error.message(), "invalid input");
    assert_eq!(error.to_string(), "invalid input");
    assert_eq!(
        std::error::Error::source(&error).unwrap().to_string(),
        "cause"
    );
}
