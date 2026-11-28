//! Bounded, process-local pairing requests and repeatable delivery of one approved Cookie.

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use rand::RngCore;

use super::types::{
    PairingCredential, PairingDecision, PairingDecisionResult, PairingRequestId, PairingTicket,
    PendingPairingRequest,
};

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PairingLimits {
    pub request_ttl_ms: u64,
    pub max_requests: usize,
    pub request_interval_ms: u64,
    pub poll_interval_ms: u64,
}

impl Default for PairingLimits {
    fn default() -> Self {
        Self {
            request_ttl_ms: 120_000,
            max_requests: 16,
            request_interval_ms: 1_000,
            poll_interval_ms: 1_000,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum RequestOutcome {
    Pending,
    Denied,
    Cancelled,
    Approved,
    Completed(String),
}

#[derive(Clone, Debug)]
struct PairingRecord {
    id: PairingRequestId,
    code: String,
    secret: String,
    authority: String,
    source_ip: Option<String>,
    expires_at: u64,
    next_poll_at: u64,
    outcome: RequestOutcome,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PairingPoll {
    Pending,
    Denied,
    Cancelled,
    Expired,
    SlowDown,
    Unavailable,
    Completed(String),
}

pub struct PairingRequests {
    limits: PairingLimits,
    records: HashMap<PairingRequestId, PairingRecord>,
    next_creation_at: u64,
}

impl PairingRequests {
    pub fn new(limits: PairingLimits) -> Self {
        Self {
            limits,
            records: HashMap::new(),
            next_creation_at: 0,
        }
    }

    /// Allocate a ticket. Repeating the browser-generated credential returns the same ticket without renewal.
    pub fn create(
        &mut self,
        authority: &str,
        source_ip: Option<String>,
        credential: PairingCredential,
    ) -> Option<PairingTicket> {
        self.prune();
        if let Some(existing) = self.records.get(&credential.id) {
            if existing.authority != authority || existing.secret != credential.secret {
                return None;
            }
            return Some(PairingTicket {
                pending: self.public_value(existing),
                secret: existing.secret.clone(),
                poll_interval_ms: self.limits.poll_interval_ms,
            });
        }
        let now = now_ms();
        if now < self.next_creation_at || self.records.len() >= self.limits.max_requests {
            return None;
        }
        let alphabet = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
        let mut rng = rand::rng();
        let mut code;
        loop {
            let mut bytes = [0u8; 8];
            rng.fill_bytes(&mut bytes);
            code = bytes
                .iter()
                .map(|byte| alphabet[(byte & 31) as usize] as char)
                .collect::<String>();
            if !self.records.values().any(|record| record.code == code) {
                break;
            }
        }
        let record = PairingRecord {
            id: credential.id,
            code,
            secret: credential.secret,
            authority: authority.to_owned(),
            source_ip,
            expires_at: now + self.limits.request_ttl_ms,
            next_poll_at: now + self.limits.poll_interval_ms,
            outcome: RequestOutcome::Pending,
        };
        let ticket = PairingTicket {
            pending: self.public_value(&record),
            secret: record.secret.clone(),
            poll_interval_ms: self.limits.poll_interval_ms,
        };
        self.next_creation_at = now + self.limits.request_interval_ms;
        self.records.insert(record.id.clone(), record);
        Some(ticket)
    }

    pub fn list(&mut self) -> Vec<PendingPairingRequest> {
        self.prune();
        self.records
            .values()
            .filter(|record| record.outcome == RequestOutcome::Pending)
            .map(|record| self.public_value(record))
            .collect()
    }

    pub fn decide(&mut self, id: &str, decision: PairingDecision) -> PairingDecisionResult {
        self.prune();
        let Some(record) = self.records.get_mut(id) else {
            return PairingDecisionResult::Unavailable;
        };
        if record.outcome == RequestOutcome::Pending {
            record.outcome = if decision == PairingDecision::Allow {
                RequestOutcome::Approved
            } else {
                RequestOutcome::Denied
            };
        }
        match record.outcome {
            RequestOutcome::Approved => PairingDecisionResult::Approved,
            RequestOutcome::Denied => PairingDecisionResult::Denied,
            _ => PairingDecisionResult::Unavailable,
        }
    }

    /// Read/cancel one ticket. Only approval can sign a Cookie, and delivery retains it until expiry.
    pub fn poll(
        &mut self,
        id: &str,
        secret: &str,
        authority: &str,
        cancel: bool,
        issue_cookie: impl FnOnce() -> Option<String>,
    ) -> PairingPoll {
        self.prune();
        let Some(record) = self.records.get_mut(id) else {
            return PairingPoll::Expired;
        };
        if record.authority != authority || record.secret != secret {
            return PairingPoll::Expired;
        }
        if cancel
            && !matches!(
                record.outcome,
                RequestOutcome::Completed(_) | RequestOutcome::Denied
            )
        {
            record.outcome = RequestOutcome::Cancelled;
        }
        if !cancel && now_ms() < record.next_poll_at {
            return PairingPoll::SlowDown;
        }
        record.next_poll_at = now_ms() + self.limits.poll_interval_ms;
        if record.outcome == RequestOutcome::Approved {
            let Some(cookie) = issue_cookie() else {
                return PairingPoll::Unavailable;
            };
            record.outcome = RequestOutcome::Completed(cookie);
        }
        match &record.outcome {
            RequestOutcome::Pending => PairingPoll::Pending,
            RequestOutcome::Denied => PairingPoll::Denied,
            RequestOutcome::Cancelled => PairingPoll::Cancelled,
            RequestOutcome::Approved => PairingPoll::Pending,
            RequestOutcome::Completed(cookie) => PairingPoll::Completed(cookie.clone()),
        }
    }

    pub fn clear(&mut self) {
        self.records.clear();
    }

    fn prune(&mut self) {
        let now = now_ms();
        self.records.retain(|_, record| record.expires_at > now);
    }

    fn public_value(&self, record: &PairingRecord) -> PendingPairingRequest {
        PendingPairingRequest {
            id: record.id.clone(),
            code: record.code.clone(),
            authority: record.authority.clone(),
            source_ip: record.source_ip.clone(),
            expires_in_ms: record.expires_at.saturating_sub(now_ms()),
        }
    }
}
