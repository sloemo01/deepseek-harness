//! Session-history resource read semantics for immutable submitted plans.

use dsh_prelude::{async_trait, serde_json::Value};

use super::{Address, Plan, Record, Session, submitted_plan};

/// Remote failure frame carried through the resource boundary without rewording.
#[derive(Clone, Debug, PartialEq)]
pub struct RemoteFailure {
    pub code: String,
    pub message: String,
    pub details: Value,
}

impl RemoteFailure {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            details: Value::Object(Default::default()),
        }
    }
}

/// A remote call either produced a Remote result or threw before one existed.
pub type HistoryCall<T> = Result<Result<T, RemoteFailure>, HistoryError>;

/// Exceptions thrown by the transport rather than returned in a Remote result.
#[derive(Clone, Debug, PartialEq)]
pub enum HistoryError {
    /// A thrown value already carrying a Remote failure code.
    Remote(RemoteFailure),
    /// A non-Remote failure, stringified at the resource boundary.
    Message(String),
}

/// Opening history page: `cursor` is the fixed log cut for later paging.
pub struct EventsPage {
    pub cursor: u64,
    pub records: Vec<Record>,
    pub has_more: bool,
}

/// Older history window requested with the fixed opening cursor.
pub struct HistoryPage {
    pub records: Vec<Record>,
    pub has_more: bool,
}

/// Narrow Session history face used by the plan resource provider.
#[async_trait(?Send)]
pub trait SessionHistory {
    async fn events(&self, session: &Session) -> HistoryCall<EventsPage>;
    async fn page(
        &self,
        session: &Session,
        through_seq: u64,
        before_seq: u64,
    ) -> HistoryCall<HistoryPage>;
}

fn invalid_address() -> RemoteFailure {
    RemoteFailure::new("plan/invalid-address", "Invalid plan resource address.")
}

fn not_found() -> RemoteFailure {
    RemoteFailure::new(
        "plan/not-found",
        "The submitted plan was not found in this Session.",
    )
}

fn read_failed(message: impl Into<String>) -> RemoteFailure {
    RemoteFailure::new("plan/read-failed", message.into())
}

fn thrown(error: HistoryError) -> RemoteFailure {
    match error {
        HistoryError::Remote(failure) => failure,
        HistoryError::Message(message) => read_failed(message),
    }
}

/// Read one immutable plan resource exactly as the TypeScript async iterable does.
///
/// The resource yields at most one frame, so this function returns `Some` for
/// that frame and `None` when cancellation wins before publication. The first
/// history read fixes `through_seq`; every older page uses that same cut and
/// the sequence of the first record in the current page.
pub async fn open_plan_resource<H>(
    remote: &H,
    address: &str,
    aborted: impl Fn() -> bool,
) -> Option<Result<Plan, RemoteFailure>>
where
    H: SessionHistory + ?Sized,
{
    if aborted() {
        return None;
    }
    let Some(target) = Address::parse(address) else {
        return Some(Err(invalid_address()));
    };
    let session = &target.session;
    let first = match remote.events(session).await {
        Ok(Ok(page)) => page,
        Ok(Err(failure)) => {
            return (!aborted()).then_some(Err(failure));
        }
        Err(error) => {
            return (!aborted()).then_some(Err(thrown(error)));
        }
    };
    if aborted() {
        return None;
    }
    let through_seq = first.cursor;
    let mut page = HistoryPage {
        records: first.records,
        has_more: first.has_more,
    };
    loop {
        for event in &page.records {
            if let Some(plan) = submitted_plan(&event.kind, &event.data)
                && plan.call_id == target.call_id
            {
                return Some(Ok(plan));
            }
        }
        let Some(before_seq) = page.records.first().map(|record| record.seq) else {
            break;
        };
        if !page.has_more {
            break;
        }
        page = match remote.page(session, through_seq, before_seq).await {
            Ok(Ok(next)) => next,
            Ok(Err(failure)) => {
                return (!aborted()).then_some(Err(failure));
            }
            Err(error) => {
                return (!aborted()).then_some(Err(thrown(error)));
            }
        };
        if aborted() {
            return None;
        }
    }
    Some(Err(not_found()))
}

/// Localize plan-owned failure codes and preserve external diagnostics verbatim.
pub fn failure_line(
    locale: dsh_ui_prelude::Locale,
    failure: &RemoteFailure,
) -> std::borrow::Cow<'static, str> {
    match failure.code.as_str() {
        "plan/invalid-address" => super::copy::message(locale, "preview.invalidAddress").into(),
        "plan/not-found" => super::copy::message(locale, "preview.notFound").into(),
        _ => failure.message.clone().into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;
    use std::cell::RefCell;

    fn event(seq: u64, call: &str) -> Record {
        Record {
            seq,
            kind: "tool/call".into(),
            data: json!({
                "name": "exit_plan_mode",
                "callId": call,
                "arguments": r##"{"plan":"# Saved plan"}"##,
            }),
        }
    }

    struct History {
        first: EventsPage,
        pages: RefCell<Vec<HistoryPage>>,
        requests: RefCell<Vec<(u64, u64)>>,
    }

    #[async_trait(?Send)]
    impl SessionHistory for History {
        async fn events(&self, _: &Session) -> HistoryCall<EventsPage> {
            Ok(Ok(EventsPage {
                cursor: self.first.cursor,
                records: self.first.records.clone(),
                has_more: self.first.has_more,
            }))
        }

        async fn page(
            &self,
            _: &Session,
            through_seq: u64,
            before_seq: u64,
        ) -> HistoryCall<HistoryPage> {
            self.requests.borrow_mut().push((through_seq, before_seq));
            Ok(Ok(self.pages.borrow_mut().remove(0)))
        }
    }

    #[test]
    fn paging_uses_the_fixed_opening_cut_and_first_record_sequence() {
        dsh_prelude::futures::executor::block_on(async {
            let history = History {
                first: EventsPage {
                    cursor: 100,
                    records: vec![Record {
                        seq: 80,
                        kind: "user/message".into(),
                        data: json!({}),
                    }],
                    has_more: true,
                },
                pages: RefCell::new(vec![HistoryPage {
                    records: vec![event(4, "call")],
                    has_more: false,
                }]),
                requests: RefCell::new(Vec::new()),
            };
            let result =
                open_plan_resource(&history, "dsh-resource://plan/session/call", || false).await;
            assert_eq!(
                result,
                Some(Ok(Plan {
                    call_id: "call".into(),
                    title: "Saved plan".into(),
                    markdown: "# Saved plan".into(),
                }))
            );
            assert_eq!(*history.requests.borrow(), vec![(100, 80)]);
        })
    }

    #[test]
    fn cancellation_before_start_and_invalid_addresses_have_resource_frames() {
        dsh_prelude::futures::executor::block_on(async {
            let history = History {
                first: EventsPage {
                    cursor: 100,
                    records: vec![],
                    has_more: false,
                },
                pages: RefCell::new(Vec::new()),
                requests: RefCell::new(Vec::new()),
            };
            assert_eq!(
                open_plan_resource(&history, "dsh-resource://plan/session/call", || true).await,
                None
            );
            let invalid = open_plan_resource(&history, "dsh-resource://plan/s/%", || false)
                .await
                .expect("invalid input is a resource failure")
                .expect_err("invalid input is not a plan");
            assert_eq!(invalid.code, "plan/invalid-address");
        })
    }
}
