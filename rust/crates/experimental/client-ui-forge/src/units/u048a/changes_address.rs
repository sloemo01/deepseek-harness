//! `dsh-resource://forge-changes` addresses of local and change-request changes tabs.

pub const CHANGES_KIND: &str = "forge-changes";
pub const CHANGES_ID: &str = "@deepseek-ai/dsh-experimental-client-ui-forge/changes";
const PREFIX: &str = "dsh-resource://forge-changes/";

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ChangesSource {
    Local,
    Change { url: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ChangesTarget {
    pub session_id: String,
    pub source: ChangesSource,
}

fn encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.as_bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(byte) {
            out.push(*byte as char)
        } else {
            out.push_str(&format!("%{byte:02X}"))
        }
    }
    out
}

fn decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            if at + 2 >= bytes.len() {
                return None;
            }
            let hex = std::str::from_utf8(&bytes[at + 1..at + 3]).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1
        }
    }
    String::from_utf8(out).ok()
}

/// Mint the address of a changes view.
pub fn changes_address(target: &ChangesTarget) -> String {
    let session = format!("{PREFIX}{}/", encode(&target.session_id));
    match &target.source {
        ChangesSource::Local => format!("{session}local"),
        ChangesSource::Change { url } => format!("{session}change/{}", encode(url)),
    }
}

/// Read the Session and source back out of a changes address.
pub fn parse_changes_address(address: &str) -> Option<ChangesTarget> {
    let rest = address.strip_prefix(PREFIX)?;
    let parts: Vec<&str> = rest.split('/').collect();
    if parts.is_empty() || parts[0].is_empty() {
        return None;
    }
    let session_id = decode(parts[0])?;
    match parts.as_slice() {
        [_, "local"] => Some(ChangesTarget {
            session_id,
            source: ChangesSource::Local,
        }),
        [_, "change", url] if !url.is_empty() => Some(ChangesTarget {
            session_id,
            source: ChangesSource::Change { url: decode(url)? },
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn round_trips_encoded_addresses() {
        let target = ChangesTarget {
            session_id: "s/1".into(),
            source: ChangesSource::Change {
                url: "https://x/y/1?q=a b".into(),
            },
        };
        assert_eq!(
            parse_changes_address(&changes_address(&target)),
            Some(target)
        );
    }
}
