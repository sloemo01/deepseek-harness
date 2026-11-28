use super::*;
use dsh_prelude::{
    futures::{
        FutureExt,
        channel::{mpsc, oneshot},
        future::LocalBoxFuture,
    },
    serde_json::{Value, json},
    tokio,
};
use std::{cell::RefCell, rc::Rc};

#[test]
fn validates_reference_graph_and_edits_drafts_without_losing_inheritance() {
    let service = SettingsSchemaService::default();
    let root = service.rehydrate(&json!({
        "uid": 5,
        "refs": {
            "5":{"type":"object","dict":{"models":6}},
            "6":{"type":"array","inner":7},
            "7":{"type":"object","dict":{"id":8}},
            "8":{"type":"string","meta":{"required":true,"pattern":{"source":"^[a-z]+$","flags":""}}}
        }
    })).unwrap();
    let path = ["models", "0", "id"].map(str::to_owned);
    assert_eq!(root.root().node_at_path(&path).unwrap().kind(), "string");
    assert_eq!(
        service
            .validate(&root, &json!({"models":[{}]}))
            .unwrap_err(),
        "$.models[0].id missing required value"
    );
    let draft = json!({});
    let next = schema::set_path(&draft, &path, json!("native")).unwrap();
    assert_eq!(draft, json!({}));
    service.validate(&root, &next).unwrap();
    assert_eq!(
        schema::delete_path(&next, &path[..2]).unwrap().into_owned(),
        json!({"models":[]})
    );
}

type Reply<T> = oneshot::Sender<Result<T, RemoteFailure>>;
enum Call {
    Describe(Reply<SettingsDescribeView>),
    Mutate(
        Vec<SettingsPathOp>,
        Option<u64>,
        Reply<SettingsNamespaceView>,
    ),
}

struct Wire(mpsc::UnboundedSender<Call>);

impl SettingsRemote for Wire {
    fn describe(&self) -> LocalBoxFuture<'_, Result<SettingsDescribeView, RemoteFailure>> {
        let (send, receive) = oneshot::channel();
        self.0.unbounded_send(Call::Describe(send)).ok().unwrap();
        async move { receive.await.unwrap() }.boxed_local()
    }

    fn mutate(
        &self,
        _: String,
        ops: Vec<SettingsPathOp>,
        revision: Option<u64>,
    ) -> LocalBoxFuture<'_, Result<SettingsNamespaceView, RemoteFailure>> {
        let (send, receive) = oneshot::channel();
        self.0
            .unbounded_send(Call::Mutate(ops, revision, send))
            .ok()
            .unwrap();
        async move { receive.await.unwrap() }.boxed_local()
    }
}

async fn describe(calls: &mut mpsc::UnboundedReceiver<Call>) -> Reply<SettingsDescribeView> {
    use dsh_prelude::futures::StreamExt;
    let Some(Call::Describe(reply)) = calls.next().await else {
        panic!("expected describe");
    };
    reply
}

async fn write(
    calls: &mut mpsc::UnboundedReceiver<Call>,
) -> (
    Vec<SettingsPathOp>,
    Option<u64>,
    Reply<SettingsNamespaceView>,
) {
    use dsh_prelude::futures::StreamExt;
    let Some(Call::Mutate(ops, revision, reply)) = calls.next().await else {
        panic!("expected mutate");
    };
    (ops, revision, reply)
}

fn row(revision: u64, enabled: bool) -> SettingsNamespaceView {
    SettingsNamespaceView {
        ns: DEVELOPER_TOOLS_NAMESPACE.into(),
        auto_generate: false,
        schema: developer_tools_schema(),
        value: json!({ "enabled": enabled }),
        base: Some(json!({"enabled": true})),
        user: None,
        applies: SettingsApplies::Live,
        secrets: vec![],
        revision,
    }
}

fn document(row: SettingsNamespaceView) -> SettingsDescribeView {
    SettingsDescribeView {
        namespaces: vec![row],
        writable: true,
        has_document: true,
    }
}

fn setup() -> (Rc<dyn SettingsRemote>, Spawn, mpsc::UnboundedReceiver<Call>) {
    let (sender, calls) = mpsc::unbounded();
    (
        Rc::new(Wire(sender)),
        Rc::new(|task| {
            tokio::task::spawn_local(task);
        }),
        calls,
    )
}

#[test]
fn leaves_the_latest_write_visible_and_discards_a_stale_read() {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(tokio::task::LocalSet::new().run_until(async {
            let (remote, spawn, mut calls) = setup();
            let mirror = SettingsDescribeMirror::new(remote.clone(), spawn.clone());
            let forms = ConfigForms::new(
                mirror.clone(),
                Rc::new(SettingsSchemaService::default()),
                remote,
                spawn,
            );
            assert!(!forms.developer_tools.enabled());
            describe(&mut calls)
                .await
                .send(Ok(document(row(1, true))))
                .unwrap();
            mirror.ensure().await;
            let form = forms.get(DEVELOPER_TOOLS_NAMESPACE);
            let published = Rc::new(RefCell::new(Vec::new()));
            let _watch = form.subscribe(Rc::new({
                let published = published.clone();
                let form = form.clone();
                move || published.borrow_mut().push(form.get_snapshot().revision)
            }));
            let refresh = mirror.load();
            let stale = describe(&mut calls).await;
            let before = form.set("enabled", Value::Bool(true));
            let after = form.unset("enabled");
            let (_, fence, reply) = write(&mut calls).await;
            assert_eq!(fence, Some(1));
            reply.send(Ok(row(2, true))).unwrap();
            assert_eq!(before.await, Ok(true));
            assert!(published.borrow().is_empty());
            let (ops, fence, reply) = write(&mut calls).await;
            assert_eq!(
                ops,
                vec![SettingsPathOp::Unset {
                    path: vec!["enabled".into()]
                }]
            );
            assert_eq!(fence, Some(2));
            reply.send(Ok(row(3, false))).unwrap();
            assert_eq!(after.await, Ok(true));
            stale.send(Ok(document(row(1, true)))).unwrap();
            describe(&mut calls)
                .await
                .send(Err(RemoteFailure::Transport("refresh failed".into())))
                .unwrap();
            refresh.await;
            assert_eq!(published.borrow().as_slice(), &[Some(3)]);
            assert_eq!(
                mirror.get_snapshot().error.as_deref(),
                Some("refresh failed")
            );
            assert!(!forms.developer_tools.enabled());
        }));
}

#[test]
fn refusal_recovers_and_disposal_drains_active_but_skips_queued_writes() {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(tokio::task::LocalSet::new().run_until(async {
            let (remote, spawn, mut calls) = setup();
            let mirror = SettingsDescribeMirror::new(remote.clone(), spawn.clone());
            let forms = ConfigForms::new(
                mirror.clone(),
                Rc::new(SettingsSchemaService::default()),
                remote,
                spawn,
            );
            describe(&mut calls)
                .await
                .send(Ok(document(row(1, true))))
                .unwrap();
            mirror.ensure().await;
            let form = forms.get(DEVELOPER_TOOLS_NAMESPACE);
            let refused = form.set("enabled", json!(false));
            let (_, _, reply) = write(&mut calls).await;
            reply
                .send(Err(RemoteFailure::Refused("conflict".into())))
                .unwrap();
            describe(&mut calls)
                .await
                .send(Ok(document(row(2, true))))
                .unwrap();
            assert_eq!(refused.await, Ok(false));
            assert_eq!(form.get_snapshot().revision, Some(2));

            let active = form.set("enabled", json!(false));
            let (_, _, reply) = write(&mut calls).await;
            let queued = form.set("enabled", json!(true));
            let drained = form.dispose();
            reply.send(Ok(row(3, false))).unwrap();
            assert_eq!(active.await, Ok(true));
            assert_eq!(queued.await, Ok(false));
            drained.await;
            assert_eq!(form.get_snapshot().revision, Some(2));
        }));
}
