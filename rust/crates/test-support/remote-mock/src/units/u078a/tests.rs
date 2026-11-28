//! Behavioral parity tests mirroring the TypeScript remote-mock specs.

use dsh_prelude::futures::{self, StreamExt};
use dsh_prelude::serde_json::{self, json};
use dsh_prelude::tokio;

use super::*;

fn value(value: serde_json::Value) -> DynamicValue {
    DynamicValue::from(value)
}

fn idle() -> AbortSignal {
    AbortSignal::idle()
}

async fn drain(stream: &mut ClientStream) -> Result<Vec<DynamicValue>, MockError> {
    let mut items = Vec::new();
    while let Some(item) = stream.next().await {
        items.push(item?);
    }
    Ok(items)
}

#[tokio::test]
async fn unary_answers_values_and_logs_global_order() {
    let mock = RemoteMock::create_default().unary(
        "session/list",
        UnaryRule::value(ok(value(json!({ "items": [] })))),
    );
    let answer = mock
        .dispatch("session/list", vec![value(json!({}))])
        .await
        .unwrap();
    assert_eq!(
        answer,
        value(json!({ "ok": true, "value": { "items": [] } }))
    );
    let calls = mock.log.calls(None);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].endpoint, "session/list");
    assert_eq!(calls[0].state, LoggedCallState::Answered);
    assert_eq!(calls[0].seq, 1);
    assert_eq!(mock.mode_of("session/list"), Some(EndpointMode::Unary));
    assert_eq!(mock.endpoints(), vec!["$events", "session/list"]);
    mock.assert_no_unmatched().unwrap();
}

#[tokio::test]
async fn unary_handlers_receive_positional_args_and_failures_settle_the_log() {
    let mock = RemoteMock::create_default()
        .unary(
            "a/echo",
            unary_sync(|args| Ok(args.first().cloned().unwrap_or(DynamicValue::Undefined))),
        )
        .unary("a/throws", unary_sync(|_| Err(MockError::new("sync boom"))));
    assert_eq!(
        mock.dispatch("a/echo", vec![1.into(), "extra".into()])
            .await
            .unwrap(),
        1.into()
    );
    assert_eq!(
        mock.dispatch("a/throws", Vec::new())
            .await
            .unwrap_err()
            .message,
        "sync boom"
    );
    let calls = mock.log.calls(None);
    assert_eq!(
        calls.iter().map(|call| call.state).collect::<Vec<_>>(),
        vec![LoggedCallState::Answered, LoggedCallState::Failed]
    );
    assert_eq!(mock.log.unmatched(), Vec::new());
}

#[tokio::test]
async fn missing_unary_rules_are_misses_not_calls() {
    let mock = RemoteMock::create_default();
    let error = mock.dispatch("a/b", Vec::new()).await.unwrap_err();
    assert!(
        error
            .message
            .contains("remote-mock: no rule for a/b; registered: $events")
    );
    assert_eq!(mock.log.calls(None), Vec::new());
    assert_eq!(mock.log.unmatched().len(), 1);
    let error = mock.assert_no_unmatched().unwrap_err();
    assert!(error.message.contains("1 unmatched request(s)"));
    assert!(error.message.contains("  a/b (unary)"));
}

#[tokio::test]
async fn native_unary_spies_consume_fifo_overrides_and_reset_to_live_defaults() {
    let mock =
        RemoteMock::create_default().unary("settings/describe", UnaryRule::value("fallback"));
    let RemoteEndpointMock::Unary(describe) = mock.remote.method("settings", "describe") else {
        panic!("unregistered endpoint must select a unary mock");
    };
    describe
        .mock_resolved_value_once("local")
        .mock_resolved_value_once("carrier");
    assert_eq!(describe.call(Vec::new()).await.unwrap(), "local".into());
    assert_eq!(
        mock.dispatch("settings/describe", Vec::new())
            .await
            .unwrap(),
        "carrier".into()
    );
    assert_eq!(
        mock.dispatch("settings/describe", Vec::new())
            .await
            .unwrap(),
        "fallback".into()
    );
    assert_eq!(describe.mock_calls().len(), 3);
    // Direct native calls are spy-visible but are not carrier log entries.
    assert_eq!(mock.log.calls(Some("settings/describe")).len(), 2);

    describe.mock_resolved_value("override");
    describe.mock_clear();
    assert_eq!(describe.mock_calls().len(), 0);
    mock.set_unary("settings/describe", UnaryRule::value("updated"));
    assert_eq!(
        mock.dispatch("settings/describe", Vec::new())
            .await
            .unwrap(),
        "override".into()
    );
    describe.mock_reset();
    assert_eq!(
        mock.dispatch("settings/describe", Vec::new())
            .await
            .unwrap(),
        "updated".into()
    );
}

#[tokio::test]
async fn rpc_payload_forms_and_malformed_payloads_match_the_carrier_contract() {
    let mock = RemoteMock::create_default()
        .unary(
            "session/list",
            UnaryRule::value(ok(value(json!({ "items": [] })))),
        )
        .unary(
            "$events/result",
            unary_sync(|args| Ok(ok(DynamicValue::Array(args)))),
        );
    assert!(
        mock.rpc
            .call(
                "/api",
                "session/list",
                DynamicValue::object([("args", DynamicValue::Array(vec![value(json!({}))]))]),
                None,
            )
            .await
            .is_ok()
    );
    let object_args =
        DynamicValue::object([("args", DynamicValue::object([("clientId", "c".into())]))]);
    let answer = mock
        .rpc
        .call("/api", "$events/result", object_args, Some(idle()))
        .await
        .unwrap();
    assert_eq!(
        answer,
        value(json!({ "ok": true, "value": [{ "clientId": "c" }] }))
    );
    let error = mock
        .rpc
        .call("/api", "a/b", "bare".into(), None)
        .await
        .unwrap_err();
    assert_eq!(
        error.message,
        "remote-mock: payload of a/b must be { args: unknown[] | object }"
    );
}

#[tokio::test]
async fn frames_end_and_open_streams_accept_live_push_end_and_fail() {
    let mock = RemoteMock::create_default()
        .stream("s/frames", frames(vec!["a".into(), "b".into()]))
        .stream("s/open", open_stream(vec!["initial".into()]));
    let mut framed = mock.open("s/frames", Vec::new(), idle()).unwrap();
    assert_eq!(
        drain(&mut framed).await.unwrap(),
        vec!["a".into(), "b".into()]
    );
    assert_eq!(
        mock.log.streams(Some("s/frames"))[0].state,
        LoggedStreamState::Ended
    );

    let mut opened = mock.open("s/open", Vec::new(), idle()).unwrap();
    assert_eq!(opened.next().await.unwrap().unwrap(), "initial".into());
    assert_eq!(mock.streams.push("s/open", "live".into(), None), 1);
    assert_eq!(opened.next().await.unwrap().unwrap(), "live".into());
    assert_eq!(mock.streams.end("s/open", None), 1);
    assert!(opened.next().await.is_none());
    assert_eq!(
        mock.log.streams(Some("s/open"))[0].state,
        LoggedStreamState::Ended
    );

    let mut failing = mock.open("s/open", Vec::new(), idle()).unwrap();
    let _ = failing.next().await;
    assert_eq!(
        mock.streams
            .fail("s/open", MockError::new("stream disconnected"), None),
        1
    );
    let error = loop {
        match failing.next().await {
            Some(Err(error)) => break error,
            Some(Ok(_)) => {}
            None => panic!("failure must be observable"),
        }
    };
    assert_eq!(error.message, "stream disconnected");
    assert_eq!(
        mock.log.streams(Some("s/open"))[1].state,
        LoggedStreamState::Failed
    );
}

#[tokio::test]
async fn scripts_receive_args_and_sync_or_async_failures_fail_the_stream() {
    let mock = RemoteMock::create_default()
        .stream(
            "s/echo",
            stream_script(|args, stream| async move {
                stream.push(DynamicValue::Array(args));
                stream.end();
                stream.end();
                stream.fail(MockError::new("too late"));
                Ok(())
            }),
        )
        .stream(
            "s/async",
            stream_script(|_args, stream| async move {
                tokio::task::yield_now().await;
                stream.push("later".into());
                stream.end();
                Ok(())
            }),
        )
        .stream(
            "s/rejects",
            stream_script(|_args, _stream| async move { Err(MockError::new("async boom")) }),
        );
    let mut echo = mock
        .open("s/echo", vec![value(json!({ "a": 1 }))], idle())
        .unwrap();
    assert_eq!(
        drain(&mut echo).await.unwrap(),
        vec![value(json!([{ "a": 1 }]))]
    );
    let mut async_stream = mock.open("s/async", Vec::new(), idle()).unwrap();
    assert_eq!(
        drain(&mut async_stream).await.unwrap(),
        vec!["later".into()]
    );
    let mut rejecting = mock.open("s/rejects", Vec::new(), idle()).unwrap();
    assert_eq!(
        drain(&mut rejecting).await.unwrap_err().message,
        "async boom"
    );
}

#[tokio::test]
async fn direct_handles_feed_owned_uplinks_and_validate_lossless_items() {
    let mock = RemoteMock::create_default().stream(
        "job/attach",
        stream_script(|args, stream| async move {
            let mut uplink = stream.uplink.clone();
            while let Some(item) = uplink.next().await {
                let item = item?;
                stream
                    .push(format!("{}:{}", args[0].display_string(), item.display_string()).into());
            }
            stream.end();
            Ok(())
        }),
    );
    let mut direct = mock
        .open("job/attach", vec!["job-1".into()], idle())
        .unwrap();
    direct.send(DynamicValue::Undefined).unwrap();
    direct.send("x".into()).unwrap();
    assert!(
        direct
            .send(DynamicValue::Error(std::sync::Arc::new(MockError::new(
                "not json"
            ))))
            .unwrap_err()
            .message
            .contains("not a lossless JSON value")
    );
    direct.end();
    direct.end();
    assert_eq!(
        drain(&mut direct).await.unwrap(),
        vec!["job-1:undefined".into(), "job-1:x".into()]
    );
    assert_eq!(
        direct.send("late".into()).unwrap_err().message,
        "remote-mock: uplink was ended"
    );
}

#[tokio::test]
async fn carrier_uplink_is_visible_to_scripts_but_not_owned_by_the_returned_handle() {
    let mock = RemoteMock::create_default().stream(
        "job/attach",
        stream_script(|args, stream| async move {
            let mut uplink = stream.uplink.clone();
            while let Some(item) = uplink.next().await {
                stream.push(
                    format!("{}:{}", args[0].display_string(), item?.display_string()).into(),
                );
            }
            stream.end();
            Ok(())
        }),
    );
    let uplink: BoxedStream = Box::pin(futures::stream::iter(vec![
        Ok(DynamicValue::from("a")),
        Ok(DynamicValue::from("b")),
    ]));
    let mut carried = mock
        .open_with_uplink("job/attach", vec!["job-2".into()], idle(), Some(uplink))
        .unwrap();
    assert_eq!(
        carried.send("x".into()).unwrap_err().message,
        "remote-mock: job/attach uplink belongs to the carrier that opened the stream"
    );
    assert_eq!(
        drain(&mut carried).await.unwrap(),
        vec!["job-2:a".into(), "job-2:b".into()]
    );
}

#[tokio::test]
async fn aborting_the_source_cancels_waiting_reads_and_the_script_signal() {
    let observed = std::sync::Arc::new(std::sync::Mutex::new(None));
    let captured = observed.clone();
    let mock = RemoteMock::create_default().stream(
        "s/open",
        stream_script(move |_args, stream| {
            *captured.lock().unwrap() = Some(stream.signal());
            stream.push("queued".into());
            async move { Ok(()) }
        }),
    );
    let controller = AbortController::new();
    let mut stream = mock
        .open("s/open", Vec::new(), controller.signal())
        .unwrap();
    assert_eq!(stream.next().await.unwrap().unwrap(), "queued".into());
    let read = tokio::spawn({
        let mut stream = stream;
        async move { stream.next().await }
    });
    tokio::task::yield_now().await;
    controller.abort(MockError::new("caller left"));
    assert!(read.await.unwrap().is_none());
    let signal = observed.lock().unwrap().clone().unwrap();
    assert!(signal.aborted());
    assert_eq!(
        mock.log.streams(Some("s/open"))[0].state,
        LoggedStreamState::Cancelled
    );
}

#[tokio::test]
async fn drained_waits_for_consumer_pulls_and_opened_counts_total_opens() {
    let mock = RemoteMock::create_default().stream("s/open", open_stream(vec!["first".into()]));
    mock.streams.drained("s/open", None).await;
    let mut stream = mock.open("s/open", Vec::new(), idle()).unwrap();
    let drained = tokio::spawn({
        let mock = mock.clone();
        async move { mock.streams.drained("s/open", None).await }
    });
    tokio::task::yield_now().await;
    assert!(!drained.is_finished());
    assert_eq!(stream.next().await.unwrap().unwrap(), "first".into());
    tokio::task::yield_now().await;
    assert!(!drained.is_finished());
    let waiting = tokio::spawn({
        let mut stream = stream;
        async move { stream.next().await }
    });
    tokio::task::yield_now().await;
    drained.await.unwrap();
    mock.streams.push("s/open", "second".into(), None);
    assert_eq!(waiting.await.unwrap().unwrap().unwrap(), "second".into());

    let opened = tokio::spawn({
        let mock = mock.clone();
        async move { mock.streams.opened("s/open", 2).await }
    });
    let second = mock.open("s/open", Vec::new(), idle()).unwrap();
    opened.await.unwrap();
    drop(second);
}

#[tokio::test]
async fn events_ready_frames_have_one_generation_per_open() {
    let mock = RemoteMock::create(RemoteMockOptions {
        host: Some(HostFacts {
            home: "/home/me".into(),
        }),
    });
    let mut first = mock
        .open("$events", vec![value(json!({}))], idle())
        .unwrap();
    assert_eq!(
        first.next().await.unwrap().unwrap(),
        value(json!({"type":"ready","clientId":"mock-client-1","host":{"home":"/home/me"}}))
    );
    let mut second = mock
        .open("$events", vec![value(json!({}))], idle())
        .unwrap();
    assert_eq!(
        second.next().await.unwrap().unwrap(),
        value(json!({"type":"ready","clientId":"mock-client-2","host":{"home":"/home/me"}}))
    );
    assert_eq!(mock.mode_of("$events"), Some(EndpointMode::Stream));
}

#[tokio::test]
async fn rpc_call_aborts_without_settling_the_pending_rule() {
    let mock = RemoteMock::create_default().unary(
        "slow/call",
        unary_async(|_args| async move {
            futures::future::pending::<()>().await;
            Ok(DynamicValue::Undefined)
        }),
    );
    let controller = AbortController::new();
    let signal = controller.signal();
    let request = tokio::spawn({
        let rpc_args = DynamicValue::object([("args", DynamicValue::Array(vec![]))]);
        let mock = mock.clone();
        async move {
            mock.rpc
                .call("/api", "slow/call", rpc_args, Some(signal))
                .await
        }
    });
    tokio::task::yield_now().await;
    controller.abort(MockError::new("caller left"));
    assert_eq!(request.await.unwrap().unwrap_err().message, "caller left");
    let calls = mock.log.calls(Some("slow/call"));
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].state, LoggedCallState::Pending);
}
