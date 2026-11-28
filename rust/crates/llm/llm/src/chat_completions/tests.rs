use std::cell::Cell;
use std::future::pending;
use std::time::SystemTime;

use futures::stream::{self as mock, BoxStream};
use serde_json::json;

use super::*;

#[tokio::test]
async fn decodes_fragmented_sse_and_orders_interleaved_tools_before_usage_and_finish() {
    let input = concat!(
        ": keepalive\r\n\r\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\r\n",
        "data: \"reasoning_content\":\"\",\"reasoning_text\":\"考\",\"content\":\"answer\",\"tool_calls\":[",
        "{\"index\":1,\"id\":\"b\",\"function\":{\"name\":\"lookup\",\"arguments\":\"{\\\"n\\\":\"}},",
        "{\"index\":0,\"id\":\"a\",\"function\":{\"name\":\"other\",\"arguments\":\"{\"}}]}}]}\r\n\r\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[",
        "{\"index\":0,\"function\":{\"arguments\":\"}\"}},",
        "{\"index\":1,\"function\":{\"arguments\":\"2}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":3,\"completion_tokens\":1,\"total_tokens\":4}}\n\n",
        "data: [DONE]\n\n",
        "data: invalid JSON after done\n\n",
    );
    let events: Vec<_> = stream::decode(mock::iter(input.as_bytes().chunks(1).map(Ok)))
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .collect::<Result<_, _>>()
        .unwrap();
    let delta =
        |index, id: Option<&str>, name: Option<&str>, arguments: &str| ChatEvent::ToolCallDelta {
            index,
            id: id.map(str::to_owned),
            name: name.map(str::to_owned),
            arguments: Some(arguments.into()),
        };
    let tool = |index, id: &str, name: &str, arguments: &str| {
        ChatEvent::ToolCall(ToolCall {
            index,
            id: id.into(),
            name: name.into(),
            arguments: arguments.into(),
        })
    };
    assert_eq!(
        events,
        [
            ChatEvent::ReasoningDelta("考".into()),
            ChatEvent::TextDelta("answer".into()),
            delta(1, Some("b"), Some("lookup"), r#"{"n":"#),
            delta(0, Some("a"), Some("other"), "{"),
            delta(0, None, None, "}"),
            delta(1, None, None, "2}"),
            tool(0, "a", "other", "{}"),
            tool(1, "b", "lookup", r#"{"n":2}"#),
            ChatEvent::Usage(Usage {
                input_tokens: 3,
                output_tokens: 1,
                total_tokens: Some(4),
            }),
            ChatEvent::Finish(FinishReason::ToolCalls),
        ]
    );
}

#[tokio::test]
async fn distinguishes_truncated_frames_invalid_payloads_and_in_band_errors() {
    let cases = [
        ("data: [DONE]\n\n", ProviderErrorKind::Network),
        ("data: invalid", ProviderErrorKind::Network),
        ("data: invalid\n\n", ProviderErrorKind::Parse),
        ("data: {}\n\n", ProviderErrorKind::Parse),
        (
            "data: {\"error\":{\"type\":\"rate_limit_error\"}}\n\n",
            ProviderErrorKind::RateLimit,
        ),
    ];
    for (input, kind) in cases {
        let events: Vec<_> = stream::decode(mock::iter([Ok(input)])).collect().await;
        assert_eq!(events, [Err(ProviderError::new(kind))]);
    }
}

#[tokio::test]
async fn length_limit_preserves_finish_without_completing_partial_tool() {
    let partial = |finish| {
        format!(
            "data: {{\"choices\":[{{\"index\":0,\"delta\":{{\"tool_calls\":[{{\"index\":0,\"id\":\"a\",\"function\":{{\"name\":\"f\",\"arguments\":\"{{\"}}}}]}},\"finish_reason\":\"{finish}\"}}]}}\n\n"
        )
    };
    let events: Vec<_> = stream::decode(mock::iter([Ok(partial("length"))]))
        .collect()
        .await;
    assert!(matches!(
        events.as_slice(),
        [
            Ok(ChatEvent::ToolCallDelta { .. }),
            Ok(ChatEvent::Finish(FinishReason::Length))
        ]
    ));
    let events: Vec<_> = stream::decode(mock::iter([Ok(partial("tool_calls"))]))
        .collect()
        .await;
    assert!(matches!(
        events.as_slice(),
        [
            Ok(ChatEvent::ToolCallDelta { .. }),
            Err(ProviderError {
                kind: ProviderErrorKind::Parse,
                ..
            })
        ]
    ));
}

#[test]
fn classifies_status_and_provider_codes_without_exposing_provider_message() {
    use ProviderErrorKind::*;
    for (status, payload, kind) in [
        (401, json!({}), Auth),
        (429, json!({}), RateLimit),
        (429, json!({"code": "insufficient_quota"}), Quota),
        (
            400,
            json!({"code": "context_length_exceeded"}),
            ContextLength,
        ),
        (
            400,
            json!({"message": "This model's maximum context length is 4096 tokens"}),
            ContextLength,
        ),
        (
            413,
            json!({"message": "request body too large"}),
            InvalidRequest,
        ),
        (408, json!({}), Timeout),
        (502, json!({"message": "upstream HTTP 401"}), Server),
    ] {
        assert_eq!(error::classify(Some(status), &payload), kind);
    }
    let error = ProviderError::in_band(&json!({"message":"provider echoed unexpected text"}));
    assert!(!error.to_string().contains("unexpected text"));
    assert_eq!(
        error::retry_after_at("1.5", SystemTime::UNIX_EPOCH),
        Some(Duration::from_millis(1500))
    );
    assert_eq!(
        error::retry_after_at("Thu, 01 Jan 1970 00:00:02 GMT", SystemTime::UNIX_EPOCH),
        Some(Duration::from_secs(2))
    );
}

#[tokio::test]
async fn retries_transient_open_and_stream_errors_only_before_publication() {
    use ProviderErrorKind::*;
    type Events = BoxStream<'static, Result<ChatEvent, ProviderError>>;
    let attempts = Cell::new(0);
    let policy = RetryPolicy {
        initial_delay: Duration::ZERO,
        ..RetryPolicy::default()
    };
    let events: Vec<_> = with_retry(policy, CancellationToken::new(), || {
        let attempt = attempts.get() + 1;
        attempts.set(attempt);
        async move {
            let stream: Events = match attempt {
                1 => return Err(ProviderError::new(RateLimit)),
                2 => mock::iter([Err(ProviderError::new(Network))]).boxed(),
                _ => mock::iter([
                    Ok(ChatEvent::TextDelta("once".into())),
                    Err(ProviderError::new(Network)),
                ])
                .boxed(),
            };
            Ok(stream)
        }
    })
    .collect()
    .await;
    assert_eq!(attempts.get(), 3);
    assert_eq!(
        events,
        [
            Ok(ChatEvent::TextDelta("once".into())),
            Err(ProviderError::new(Network))
        ]
    );

    let attempts = Cell::new(0);
    let events: Vec<_> = with_retry(
        RetryPolicy {
            max_retries: 1,
            ..policy
        },
        CancellationToken::new(),
        || {
            attempts.set(attempts.get() + 1);
            async { Err::<Events, _>(ProviderError::new(Server)) }
        },
    )
    .collect()
    .await;
    assert_eq!(attempts.get(), 2);
    assert_eq!(events, [Err(ProviderError::new(Server))]);
}

#[tokio::test]
async fn cancellation_interrupts_open_body_and_backoff() {
    use ProviderErrorKind::*;
    type Events = BoxStream<'static, Result<ChatEvent, ProviderError>>;
    for phase in 0..3 {
        let cancel = CancellationToken::new();
        let mut events = std::pin::pin!(with_retry(
            RetryPolicy::default(),
            cancel.clone(),
            || async {
                match phase {
                    0 => pending::<Result<Events, ProviderError>>().await,
                    1 => Ok(mock::pending().boxed()),
                    _ => Err(ProviderError::new(Server)),
                }
            }
        ));
        let mut next = events.next();
        assert!(futures::poll!(&mut next).is_pending());
        cancel.cancel();
        assert_eq!(next.await, Some(Err(ProviderError::new(Cancelled))));
        assert_eq!(events.next().await, None);
    }
}

#[test]
fn backoff_is_bounded_and_uses_acceptable_provider_delay() {
    let policy = RetryPolicy {
        jitter_ratio: 0.0,
        ..RetryPolicy::default()
    };
    let mut error = ProviderError::new(ProviderErrorKind::RateLimit);
    assert_eq!(policy.delay(0, &error), Some(Duration::from_millis(500)));
    assert_eq!(policy.delay(2, &error), Some(Duration::from_secs(2)));
    assert_eq!(policy.delay(50, &error), Some(Duration::from_secs(10)));
    error.retry_after = Some(Duration::from_secs(3));
    assert_eq!(policy.delay(0, &error), Some(Duration::from_secs(3)));
    error.retry_after = Some(Duration::from_secs(30));
    assert_eq!(policy.delay(0, &error), None);
}

#[test]
fn nim_seam_preserves_version_prefix_and_does_not_resolve_key_on_construction() {
    let client = ChatCompletions::new(ChatConfig {
        base_url: "https://integrate.api.nvidia.com/v1/".into(),
        model: "provider/deployed-model-id".into(),
        api_key_env: "NVIDIA_NIM_API_KEY".into(),
        retry: RetryPolicy::default(),
        read_timeout: Duration::from_secs(30),
    })
    .unwrap();
    assert_eq!(
        client.endpoint.as_str(),
        "https://integrate.api.nvidia.com/v1/chat/completions"
    );
}
