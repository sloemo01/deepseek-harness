//! One service-owned, single-use browser login invitation.

use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

use super::base64::encode_base64_url;
use super::types::{RemoteLoginId, RemoteLoginState, RemoteLoginTicket};

#[derive(Clone, Debug, PartialEq, Eq)]
enum TicketKind {
    Pending([u8; 32]),
    Used,
    Expired,
    Cancelled,
}

#[derive(Clone, Debug)]
struct Ticket {
    id: RemoteLoginId,
    expires_at: u64,
    kind: TicketKind,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
fn digest(token: &str) -> [u8; 32] {
    let mut output = [0u8; 32];
    output.copy_from_slice(&Sha256::digest(token.as_bytes()));
    output
}

/// Outstanding QR invitation. Regeneration replaces the credential without retaining it.
#[derive(Default)]
pub struct LoginTickets {
    ticket: Option<Ticket>,
}

impl LoginTickets {
    pub fn create(&mut self, root: &str, lifetime_ms: u64) -> Result<RemoteLoginTicket, String> {
        let token = encode_base64_url(&rand::random::<[u8; 32]>());
        let id = uuid::Uuid::new_v4().to_string();
        let expires_at = now_ms() + lifetime_ms;
        let mut root = root.trim_end_matches('/').to_owned();
        root.push('/');
        let url = format!("{root}?login=qr#{token}");
        if url.len() > 2331 {
            return Err(
                "remote-connection/url-too-long: The application URL exceeds QR code capacity."
                    .into(),
            );
        }
        self.ticket = Some(Ticket {
            id: id.clone(),
            expires_at,
            kind: TicketKind::Pending(digest(&token)),
        });
        Ok(RemoteLoginTicket {
            id,
            url,
            lifetime_ms,
        })
    }

    pub fn state(&mut self, id: Option<&str>) -> RemoteLoginState {
        let Some(id) = id else {
            return RemoteLoginState::None;
        };
        self.expire();
        if self.ticket.as_ref().is_some_and(|ticket| ticket.id == id) {
            match self.ticket.as_ref().expect("checked").kind {
                TicketKind::Pending(_) => RemoteLoginState::Pending,
                TicketKind::Used => RemoteLoginState::Used,
                TicketKind::Expired => RemoteLoginState::Expired,
                TicketKind::Cancelled => RemoteLoginState::Cancelled,
            }
        } else {
            RemoteLoginState::Replaced
        }
    }

    pub fn cancel(&mut self, id: &str) {
        self.expire();
        if let Some(ticket) = &self.ticket {
            if ticket.id == id && matches!(ticket.kind, TicketKind::Pending(_)) {
                self.ticket = Some(Ticket {
                    id: id.to_owned(),
                    expires_at: ticket.expires_at,
                    kind: TicketKind::Cancelled,
                });
            }
        }
    }

    /// Atomically validate and consume the credential. Only its first valid exchange succeeds.
    pub fn consume(&mut self, token: &str) -> bool {
        self.expire();
        let Some(ticket) = &self.ticket else {
            return false;
        };
        let TicketKind::Pending(expected) = ticket.kind else {
            return false;
        };
        if expected != digest(token) {
            return false;
        }
        self.ticket = Some(Ticket {
            id: ticket.id.clone(),
            expires_at: ticket.expires_at,
            kind: TicketKind::Used,
        });
        true
    }

    pub fn dispose(&mut self) {
        self.ticket = None;
    }

    fn expire(&mut self) {
        if let Some(ticket) = &self.ticket {
            if matches!(ticket.kind, TicketKind::Pending(_)) && now_ms() >= ticket.expires_at {
                self.ticket = Some(Ticket {
                    id: ticket.id.clone(),
                    expires_at: ticket.expires_at,
                    kind: TicketKind::Expired,
                });
            }
        }
    }
}
