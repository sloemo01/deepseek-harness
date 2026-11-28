use super::*;

#[test]
fn unread_read_and_acknowledge_semantics() {
    let service = SessionStatusService::new();
    service.complete_turn("s", 3, true);
    let exists = |id: &SessionId| id == "s";
    let unread = service
        .mark("s", SessionReadAction::Unread, exists)
        .expect("unread mark");
    assert!(unread.manual_unread);
    assert_eq!(unread.read_turn, 0);

    let acknowledged = service
        .mark(
            "s",
            SessionReadAction::Acknowledge { through_turn: 2 },
            exists,
        )
        .expect("acknowledge");
    assert!(acknowledged.manual_unread);
    assert_eq!(acknowledged.read_turn, 2);

    let read = service
        .mark("s", SessionReadAction::Read { through_turn: 99 }, exists)
        .expect("read");
    assert!(!read.manual_unread);
    assert_eq!(read.read_turn, 3);
}

#[test]
fn completion_unread_hidden_only_for_visible_open_view() {
    let mut status = UiSessionStatus::new();
    status.reconcile_catalog(
        vec![SessionStatusRow {
            id: "s".into(),
            running: false,
            retained_by_main_view: true,
        }],
        true,
    );
    status.set_reading_snapshot(SessionReadSnapshot {
        ready: true,
        items: [(
            "s".to_owned(),
            SessionReadState {
                session_id: "s".into(),
                completed_turn: 2,
                failed: true,
                read_turn: 1,
                manual_unread: false,
            },
        )]
        .into_iter()
        .collect(),
    });
    assert!(status.snapshot()["s"].completion_unread);

    status.set_viewed_session(Some("s".into()), Some("open".to_owned()));
    status.set_view_visible(true);
    assert!(!status.snapshot()["s"].completion_unread);

    status.set_view_visible(false);
    let value = &status.snapshot()["s"];
    assert!(value.completion_unread);
    assert!(value.completion_failed);
}

#[tokio::test]
async fn follower_receives_ordered_changes_and_close_discards() {
    let follower = SessionReadFollower::new();
    let state = SessionReadState {
        session_id: "s".into(),
        completed_turn: 1,
        failed: false,
        read_turn: 0,
        manual_unread: false,
    };
    follower.push_changed(state.clone());
    assert_eq!(
        follower.read().await,
        Ok(Some(SessionReadFrame::Changed { state }))
    );
    follower.push_changed(SessionReadState::default());
    follower.close();
    assert_eq!(follower.read().await, Ok(None));
}
