//! Worker-side admission, execution, and bounded settlement of non-CDP queries.

use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, Weak};

use crate::units::u046a::cdp::INSPECTOR_PROTOCOL_VERSION;
use crate::units::u046a::cordis::CordisRuntimeTree;
use crate::units::u046a::ids::{
    InspectorQueryRequestId, InspectorSourceGeneration, InspectorSourceId,
};
use crate::units::u046a::json::serializable_byte_length;
use crate::units::u046a::protocol::{
    InspectorQuery, InspectorQueryError, InspectorQueryErrorCode, InspectorQueryOutcome,
    InspectorQueryRequestFrame, InspectorQueryResponseFrame, InspectorQueryResult,
    is_inspector_query_request_envelope, parse_inspector_query_frame_identity,
    parse_inspector_query_request_frame,
};

/// Read-only access to the latest committed consumer-neutral Cordis tree.
pub trait CordisRuntimeTreeReader: Send {
    fn get_tree(&self) -> Result<CordisRuntimeTree, String>;
}

impl<F> CordisRuntimeTreeReader for F
where
    F: Fn() -> Result<CordisRuntimeTree, String> + Send,
{
    fn get_tree(&self) -> Result<CordisRuntimeTree, String> {
        self()
    }
}

/// Carrier operations owned by one Worker query peer.
pub trait InspectorQueryPeerTransport: Send {
    fn send(&self, frame: InspectorQueryResponseFrame);
    fn close(&self, code: u16, reason: &str);
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct AcceptedGeneration {
    source_id: InspectorSourceId,
    generation: InspectorSourceGeneration,
}

#[derive(Default)]
struct RouterState {
    peers: HashSet<usize>,
    active_by_source: HashMap<
        String,
        (
            InspectorSourceGeneration,
            usize,
            Weak<Mutex<InspectorQueryPeer>>,
        ),
    >,
    next_peer_id: usize,
}

/// Creates isolated query peers over one shared semantic reader.
pub struct InspectorQueryRouter {
    reader: Arc<dyn CordisRuntimeTreeReader>,
    max_frame_bytes: usize,
    state: Arc<Mutex<RouterState>>,
}

impl InspectorQueryRouter {
    pub fn new(reader: Arc<dyn CordisRuntimeTreeReader>, max_frame_bytes: usize) -> Self {
        Self {
            reader,
            max_frame_bytes,
            state: Arc::new(Mutex::new(RouterState::default())),
        }
    }

    /// Create query state for one Host message port or Client WebSocket.
    pub fn open(
        &mut self,
        transport: Arc<dyn InspectorQueryPeerTransport>,
    ) -> Arc<Mutex<InspectorQueryPeer>> {
        let (id, state_weak) = {
            let mut state = self.state.lock().expect("query router state poisoned");
            let id = state.next_peer_id;
            state.next_peer_id += 1;
            state.peers.insert(id);
            (id, Arc::downgrade(&self.state))
        };
        let peer = Arc::new(Mutex::new(InspectorQueryPeer {
            id,
            accepted: None,
            in_flight: HashMap::new(),
            closed: false,
            reader: self.reader.clone(),
            max_frame_bytes: self.max_frame_bytes,
            transport,
            router: state_weak,
            self_ref: Weak::new(),
        }));
        if let Ok(mut inner) = peer.lock() {
            inner.self_ref = Arc::downgrade(&peer);
        }
        if let Ok(mut state) = self.state.lock() {
            state
                .active_by_source
                .retain(|_, (_, _, weak)| weak.upgrade().is_some());
        }
        peer
    }

    /// Revoke query access when the source registry closes one generation.
    pub fn disconnect(&self, source: &crate::units::u046a::protocol::InspectorSourceDescriptor) {
        let peer = {
            let mut state = self.state.lock().expect("query router state poisoned");
            match state.active_by_source.get(source.source_id.as_str()) {
                Some((generation, _, weak)) if *generation == source.generation => {
                    let weak = weak.clone();
                    state.active_by_source.remove(source.source_id.as_str());
                    weak.upgrade()
                }
                _ => None,
            }
        };
        if let Some(peer) = peer {
            if let Ok(mut peer) = peer.lock() {
                peer.revoke(&source.source_id, &source.generation);
            }
        }
    }

    /// Revoke every peer during Worker shutdown.
    pub fn close(&self) {
        let peers: Vec<_> = {
            let mut state = self.state.lock().expect("query router state poisoned");
            let peers = state
                .active_by_source
                .values()
                .filter_map(|(_, _, weak)| weak.upgrade())
                .collect();
            state.active_by_source.clear();
            state.peers.clear();
            peers
        };
        for peer in peers {
            if let Ok(mut peer) = peer.lock() {
                peer.close();
            }
        }
    }
}

/// Query protocol state associated with exactly one source carrier.
pub struct InspectorQueryPeer {
    id: usize,
    accepted: Option<AcceptedGeneration>,
    in_flight: HashMap<InspectorQueryRequestId, AcceptedGeneration>,
    closed: bool,
    reader: Arc<dyn CordisRuntimeTreeReader>,
    max_frame_bytes: usize,
    transport: Arc<dyn InspectorQueryPeerTransport>,
    router: Weak<Mutex<RouterState>>,
    self_ref: Weak<Mutex<InspectorQueryPeer>>,
}

impl InspectorQueryPeer {
    /// Admit the source generation after the source registry accepts it.
    pub fn accept(&mut self, source_id: InspectorSourceId, generation: InspectorSourceGeneration) {
        if self.closed {
            return;
        }
        let accepted = AcceptedGeneration {
            source_id,
            generation,
        };
        self.accepted = Some(accepted.clone());
        self.in_flight.clear();
        if let Some(router) = self.router.upgrade() {
            if let Ok(mut state) = router.lock() {
                state
                    .active_by_source
                    .retain(|_, (_, peer, _)| *peer != self.id);
                state.active_by_source.insert(
                    accepted.source_id.to_string(),
                    (accepted.generation.clone(), self.id, self.self_ref.clone()),
                );
            }
        }
    }

    /// Revoke one generation while leaving its carrier available for a later source/open.
    pub fn revoke(
        &mut self,
        source_id: &InspectorSourceId,
        generation: &InspectorSourceGeneration,
    ) {
        if self.accepted.as_ref().is_some_and(|accepted| {
            accepted.source_id == *source_id && accepted.generation == *generation
        }) {
            self.accepted = None;
            self.in_flight.clear();
        }
    }

    /// Consume a decoded carrier value when it belongs to the query protocol.
    pub fn receive(&mut self, value: &Value) -> bool {
        if !is_inspector_query_request_envelope(value) {
            return false;
        }
        let frame = match parse_inspector_query_request_frame(value) {
            Ok(frame) if serializable_byte_length(value) <= self.max_frame_bytes => frame,
            Ok(_) => {
                self.reject_malformed(
                    value,
                    &format!(
                        "inspector protocol: query request exceeds {} bytes",
                        self.max_frame_bytes
                    ),
                );
                return true;
            }
            Err(error) => {
                self.reject_malformed(value, &error);
                return true;
            }
        };
        let accepted = self.accepted.clone();
        if self.closed
            || accepted.is_none()
            || accepted.as_ref().is_some_and(|accepted| {
                !self.is_registered(accepted)
                    || accepted.source_id != frame.source_id
                    || accepted.generation != frame.generation
            })
        {
            self.send_failure(
                &frame,
                InspectorQueryErrorCode::StaleSource,
                "Inspector query does not belong to the accepted source generation",
            );
            return true;
        }
        if self.in_flight.contains_key(&frame.request_id) {
            self.send_failure(
                &frame,
                InspectorQueryErrorCode::InvalidRequest,
                "Inspector query requestId is already in flight",
            );
            return true;
        }
        let accepted = accepted.expect("acceptance was checked above");
        self.in_flight
            .insert(frame.request_id.clone(), accepted.clone());
        self.execute(frame, accepted);
        true
    }

    /// Stop this peer and suppress completion from in-flight readers.
    pub fn close(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        self.accepted = None;
        self.in_flight.clear();
        if let Some(router) = self.router.upgrade() {
            if let Ok(mut state) = router.lock() {
                state.peers.remove(&self.id);
                state
                    .active_by_source
                    .retain(|_, (_, peer, _)| *peer != self.id);
            }
        }
    }

    fn execute(&mut self, frame: InspectorQueryRequestFrame, accepted: AcceptedGeneration) {
        let result = match frame.query {
            InspectorQuery::CordisTreeGet => self
                .reader
                .get_tree()
                .map(|tree| InspectorQueryResult::CordisTreeGet { tree }),
        };
        if !self.can_reply(&frame, &accepted) {
            return;
        }
        match result {
            Ok(result) => {
                let response = InspectorQueryResponseFrame {
                    v: INSPECTOR_PROTOCOL_VERSION,
                    t: "query/response".to_owned(),
                    source_id: frame.source_id.clone(),
                    generation: frame.generation.clone(),
                    request_id: frame.request_id.clone(),
                    outcome: InspectorQueryOutcome::Ok { ok: true, result },
                };
                if serializable_byte_length(&response) > self.max_frame_bytes {
                    self.send_failure(
                        &frame,
                        InspectorQueryErrorCode::ResultTooLarge,
                        &format!(
                            "Inspector query result exceeds {} bytes",
                            self.max_frame_bytes
                        ),
                    );
                } else {
                    self.deliver(response);
                }
            }
            Err(error) => self.send_failure(&frame, InspectorQueryErrorCode::InternalError, &error),
        }
        if self.in_flight.get(&frame.request_id) == Some(&accepted) {
            self.in_flight.remove(&frame.request_id);
        }
    }

    fn reject_malformed(&mut self, value: &Value, message: &str) {
        match parse_inspector_query_frame_identity(value) {
            Ok((source_id, generation, request_id)) => {
                let frame = InspectorQueryRequestFrame {
                    v: INSPECTOR_PROTOCOL_VERSION,
                    t: "query/request".to_owned(),
                    source_id,
                    generation,
                    request_id,
                    query: InspectorQuery::CordisTreeGet,
                };
                self.send_failure(&frame, InspectorQueryErrorCode::InvalidRequest, message);
            }
            Err(_) => self.reject_transport(1008, message),
        }
    }

    fn send_failure(
        &mut self,
        frame: &InspectorQueryRequestFrame,
        code: InspectorQueryErrorCode,
        message: &str,
    ) {
        if self.closed {
            return;
        }
        let response = InspectorQueryResponseFrame {
            v: INSPECTOR_PROTOCOL_VERSION,
            t: "query/response".to_owned(),
            source_id: frame.source_id.clone(),
            generation: frame.generation.clone(),
            request_id: frame.request_id.clone(),
            outcome: InspectorQueryOutcome::Err {
                ok: false,
                error: InspectorQueryError {
                    code,
                    message: message.to_owned(),
                },
            },
        };
        if serializable_byte_length(&response) > self.max_frame_bytes {
            self.reject_transport(1009, "Inspector query error exceeds the frame limit");
            return;
        }
        self.deliver(response);
    }

    fn can_reply(&self, frame: &InspectorQueryRequestFrame, accepted: &AcceptedGeneration) -> bool {
        !self.closed
            && self.accepted.as_ref() == Some(accepted)
            && self.is_registered(accepted)
            && self.in_flight.get(&frame.request_id) == Some(accepted)
    }

    fn is_registered(&self, accepted: &AcceptedGeneration) -> bool {
        let Some(router) = self.router.upgrade() else {
            return false;
        };
        let Ok(state) = router.lock() else {
            return false;
        };
        state
            .active_by_source
            .get(accepted.source_id.as_str())
            .is_some_and(|(generation, peer, _)| {
                *generation == accepted.generation && *peer == self.id
            })
    }

    fn deliver(&mut self, frame: InspectorQueryResponseFrame) {
        self.transport.send(frame);
    }

    fn reject_transport(&mut self, code: u16, reason: &str) {
        self.close();
        self.transport
            .close(code, &reason.chars().take(123).collect::<String>());
    }
}
