//! Canonical sidebar-chat resource addresses and drag/drop wire vocabulary.

use dsh_ui_prelude::gpui::http_client::Url;

use crate::units::u156a::model::{SubagentAddress as CatalogSubagentAddress, SubagentMode};

/// Drag data type the Session list sets to a dragged row's Session id.
pub const SESSION_DRAG_TYPE: &str = "application/x-dsh-session";

/// Stable implementation identity for the Sidebar tab body.
pub const SUBAGENT_CHAT_ID: &str = "@deepseek-ai/dsh-client-ui-subagent";

/// Resource-address prefix for an embedded Session chat.
pub const SUBAGENT_CHAT_ADDRESS: &str = "dsh-resource://subagentchat/session/";

/// Opaque Session identity at this client boundary.
pub type SessionId = String;
/// Opaque docked right-Sidebar pane identity.
pub type PaneId = String;

/// The only modes routable through a durable direct-parent subagent address.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SubagentChatMode {
    OneShot,
    Continuable,
    Unknown,
}

impl SubagentChatMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OneShot => "one-shot",
            Self::Continuable => "continuable",
            Self::Unknown => "unknown",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "one-shot" => Some(Self::OneShot),
            "continuable" => Some(Self::Continuable),
            "unknown" => Some(Self::Unknown),
            _ => None,
        }
    }
}

/// Durable parent/child browsing address accepted by the sidebar-chat resource.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SubagentChatAddress {
    pub parent_session_id: SessionId,
    pub child_session_id: SessionId,
    pub mode: SubagentChatMode,
}

/// The catalog model also admits external rows; those rows are never routable
/// through `subagentchat` because the TypeScript address union has no external case.
impl TryFrom<&CatalogSubagentAddress> for SubagentChatAddress {
    type Error = ();

    fn try_from(address: &CatalogSubagentAddress) -> Result<Self, Self::Error> {
        let mode = match address.mode {
            SubagentMode::OneShot => SubagentChatMode::OneShot,
            SubagentMode::Continuable => SubagentChatMode::Continuable,
            SubagentMode::Unknown => SubagentChatMode::Unknown,
            SubagentMode::External => return Err(()),
        };
        Ok(Self {
            parent_session_id: address.parent_session_id.clone(),
            child_session_id: address.child_session_id.clone(),
            mode,
        })
    }
}

/// Target encoded by a sidebar-chat resource: either a root Session id or a
/// durable parent/child subagent address.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SessionTarget {
    Session(SessionId),
    Subagent(SubagentChatAddress),
}

fn hex(byte: u8) -> [u8; 2] {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    [HEX[(byte >> 4) as usize], HEX[(byte & 15) as usize]]
}

fn percent_encoded(input: &str, mut plain: impl FnMut(u8) -> bool) -> String {
    let mut out = String::with_capacity(input.len());
    for &byte in input.as_bytes() {
        if plain(byte) {
            out.push(byte as char);
        } else {
            let [high, low] = hex(byte);
            out.push('%');
            out.push(high as char);
            out.push(low as char);
        }
    }
    out
}

/// JavaScript `encodeURIComponent`: ASCII alphanumerics and `-_.!~*'()` stay literal.
pub fn encode_uri_component(value: &str) -> String {
    percent_encoded(value, |byte| {
        byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
            )
    })
}

/// `URLSearchParams` application/x-www-form-urlencoded byte escaping. Spaces
/// become `+`; alphanumeric plus `*-._` stay literal.
pub fn encode_search_param(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for &byte in value.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'*' | b'-' | b'.' | b'_') {
            out.push(byte as char);
        } else if byte == b' ' {
            out.push('+');
        } else {
            let [high, low] = hex(byte);
            out.push('%');
            out.push(high as char);
            out.push(low as char);
        }
    }
    out
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Strict `decodeURIComponent`: malformed percent triplets and ill-formed UTF-8 fail.
pub fn decode_uri_component(value: &str) -> Option<String> {
    let input = value.as_bytes();
    let mut bytes = Vec::with_capacity(input.len());
    let mut index = 0;
    while index < input.len() {
        if input[index] != b'%' {
            bytes.push(input[index]);
            index += 1;
            continue;
        }
        if index + 2 >= input.len() {
            return None;
        }
        let high = hex_value(input[index + 1])?;
        let low = hex_value(input[index + 2])?;
        bytes.push((high << 4) | low);
        index += 3;
    }
    String::from_utf8(bytes).ok()
}

/// `URLSearchParams` decoding for one query component: `+` means space,
/// valid percent triplets decode as bytes, malformed percent sequences stay
/// literal, and invalid UTF-8 becomes the replacement character rather than an error.
pub fn decode_search_param(value: &str) -> String {
    let input = value.as_bytes();
    let mut bytes = Vec::with_capacity(input.len());
    let mut index = 0;
    while index < input.len() {
        match input[index] {
            b'+' => {
                bytes.push(b' ');
                index += 1;
            }
            b'%' if index + 2 < input.len()
                && hex_value(input[index + 1]).is_some()
                && hex_value(input[index + 2]).is_some() =>
            {
                let high = hex_value(input[index + 1]).expect("checked hex");
                let low = hex_value(input[index + 2]).expect("checked hex");
                bytes.push((high << 4) | low);
                index += 3;
            }
            byte => {
                bytes.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Address one subagent Session together with the routing facts needed to restore it.
pub fn subagent_chat_address(address: &SubagentChatAddress) -> String {
    format!(
        "{}{}?parent={}&mode={}",
        SUBAGENT_CHAT_ADDRESS,
        encode_uri_component(&address.child_session_id),
        encode_search_param(&address.parent_session_id),
        encode_search_param(address.mode.as_str()),
    )
}

/// Address one root Session, which carries no routing query.
pub fn session_chat_address(session_id: &str) -> String {
    format!(
        "{}{}",
        SUBAGENT_CHAT_ADDRESS,
        encode_uri_component(session_id)
    )
}

/// Parse one canonical Sidebar chat resource address.
///
/// URL structural parsing intentionally goes through the same WHATWG URL
/// implementation exposed by GPUI's HTTP client. After that, the checks mirror
/// the oracle exactly: scheme, lowercase host, exactly `/session/<id>`, strict
/// `decodeURIComponent` for the id, and first-value `URLSearchParams` query reads.
pub fn parse_subagent_chat_address(value: &str) -> Option<SessionTarget> {
    let url = Url::parse(value).ok()?;
    if url.scheme() != "dsh-resource" || url.host_str()?.to_ascii_lowercase() != "subagentchat" {
        return None;
    }
    let parts: Vec<&str> = url
        .path()
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    if parts.len() != 2 || parts[0] != "session" {
        return None;
    }
    let session_id = decode_uri_component(parts[1])?;
    let query = url.query().unwrap_or("");
    if query.is_empty() {
        return Some(SessionTarget::Session(session_id));
    }

    let mut parent = None;
    let mut mode = None;
    for pair in query.split('&') {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        let value = decode_search_param(value);
        match decode_search_param(name).as_str() {
            "parent" if parent.is_none() => parent = Some(value),
            "mode" if mode.is_none() => mode = Some(value),
            _ => {}
        }
    }
    let parent_session_id = parent.filter(|value| !value.is_empty())?;
    let mode = SubagentChatMode::parse(mode?.as_str())?;
    Some(SessionTarget::Subagent(SubagentChatAddress {
        parent_session_id,
        child_session_id: session_id,
        mode,
    }))
}

/// Viewport rectangle, in px, where a dragged Session can land.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionDropTarget {
    /// Docked Sidebar pane the Session opens in; absent for the area a collapsed Sidebar would open in.
    pub pane_id: Option<PaneId>,
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

/// A Session row in flight and where it can land.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionDrag {
    pub session_id: SessionId,
    pub targets: Vec<SessionDropTarget>,
}

/// Typed GPUI payload corresponding to `application/x-dsh-session` in the browser oracle.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SessionDragPayload {
    pub session_id: SessionId,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address(child: &str) -> SubagentChatAddress {
        SubagentChatAddress {
            parent_session_id: "parent id/🐋".into(),
            child_session_id: child.into(),
            mode: SubagentChatMode::Continuable,
        }
    }

    #[test]
    fn encoding_matches_javascript_escaping_domains() {
        assert_eq!(
            encode_uri_component("a b/🐋!~*'()"),
            "a%20b%2F%F0%9F%90%8B!~*'()"
        );
        assert_eq!(
            encode_search_param("a b/🐋!~*'()"),
            "a+b%2F%F0%9F%90%8B%21%7E*%27%28%29"
        );
    }

    #[test]
    fn root_address_round_trips() {
        let encoded = session_chat_address("root session/🐋");
        assert_eq!(
            encoded,
            "dsh-resource://subagentchat/session/root%20session%2F%F0%9F%90%8B"
        );
        assert_eq!(
            parse_subagent_chat_address(&encoded),
            Some(SessionTarget::Session("root session/🐋".into()))
        );
    }

    #[test]
    fn subagent_address_round_trips() {
        let target = address("child session/🐋");
        let encoded = subagent_chat_address(&target);
        assert_eq!(
            encoded,
            "dsh-resource://subagentchat/session/child%20session%2F%F0%9F%90%8B?parent=parent+id%2F%F0%9F%90%8B&mode=continuable"
        );
        assert_eq!(
            parse_subagent_chat_address(&encoded),
            Some(SessionTarget::Subagent(target))
        );
    }

    #[test]
    fn oracle_fixture_ids_round_trip() {
        let target = SubagentChatAddress {
            parent_session_id: "parent/a".into(),
            child_session_id: "child#1".into(),
            mode: SubagentChatMode::Continuable,
        };
        let encoded = subagent_chat_address(&target);
        assert_eq!(
            encoded,
            "dsh-resource://subagentchat/session/child%231?parent=parent%2Fa&mode=continuable"
        );
        assert_eq!(
            parse_subagent_chat_address(&encoded),
            Some(SessionTarget::Subagent(target))
        );
        assert_eq!(
            parse_subagent_chat_address(&session_chat_address("child#1")),
            Some(SessionTarget::Session("child#1".into()))
        );
    }

    #[test]
    fn search_params_decode_malformed_percent_like_url_search_params() {
        assert_eq!(decode_search_param("%zz"), "%zz");
        assert_eq!(decode_search_param("%E0%A4%A"), "�%A");
        assert_eq!(
            parse_subagent_chat_address(
                "dsh-resource://subagentchat/session/c?parent=%zz&mode=continuable"
            ),
            Some(SessionTarget::Subagent(SubagentChatAddress {
                parent_session_id: "%zz".into(),
                child_session_id: "c".into(),
                mode: SubagentChatMode::Continuable,
            }))
        );
    }

    #[test]
    fn parser_accepts_canonical_case_and_fragment_like_url() {
        assert_eq!(
            parse_subagent_chat_address("DSH-RESOURCE://SUBAGENTCHAT/session/root#fragment"),
            Some(SessionTarget::Session("root".into()))
        );
    }

    #[test]
    fn parser_rejects_other_shapes_and_bad_routing_query() {
        for value in [
            "https://subagentchat/session/root",
            "dsh-resource://other/session/root",
            "dsh-resource://subagentchat/session",
            "dsh-resource://subagentchat/session/a/b",
            "dsh-resource://subagentchat/session/%E0%A4%A",
            "dsh-resource://subagentchat/session/root?mode=continuable",
            "dsh-resource://subagentchat/session/root?parent=&mode=continuable",
            "dsh-resource://subagentchat/session/root?parent=p&mode=external",
        ] {
            assert_eq!(parse_subagent_chat_address(value), None, "{value}");
        }
    }

    #[test]
    fn duplicate_query_uses_first_value() {
        assert_eq!(
            parse_subagent_chat_address(
                "dsh-resource://subagentchat/session/c?parent=p1&parent=p2&mode=unknown&mode=continuable"
            ),
            Some(SessionTarget::Subagent(SubagentChatAddress {
                parent_session_id: "p1".into(),
                child_session_id: "c".into(),
                mode: SubagentChatMode::Unknown,
            }))
        );
    }
}
