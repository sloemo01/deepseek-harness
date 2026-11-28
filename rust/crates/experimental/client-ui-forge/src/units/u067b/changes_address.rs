//! `dsh-resource://forge-changes` addresses of local and change-request changes tabs.

use crate::units::u048a::status::number_of;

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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChangesParams {
    pub path: Option<String>,
    pub lens: Option<String>,
}

fn encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.as_bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(byte) {
            out.push(*byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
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
            at += 1;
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
    let mut parts = rest.split('/');
    let session = parts.next().unwrap_or("");
    if session.is_empty() {
        return None;
    }
    let kind = parts.next();
    let url = parts.next();
    if parts.next().is_some() {
        return None;
    }
    let session_id = decode(session)?;
    match (kind, url) {
        (Some("local"), None) => Some(ChangesTarget {
            session_id,
            source: ChangesSource::Local,
        }),
        (Some("change"), Some(url)) if !url.is_empty() => Some(ChangesTarget {
            session_id,
            source: ChangesSource::Change { url: decode(url)? },
        }),
        _ => None,
    }
}

/// Name a changes view in the current language.
pub fn changes_title(
    source: &ChangesSource,
    mut t: impl FnMut(&str, &[(&str, &str)]) -> String,
) -> String {
    match source {
        ChangesSource::Local => t("changes.local.title", &[]),
        ChangesSource::Change { url } => match number_of(url, None) {
            Some(number) => t("diff.tabNumbered", &[("number", &number.to_string())]),
            None => t("diff.tab", &[]),
        },
    }
}

/// Native projection of the sidebar-right registry definition.
pub struct ChangesDefinition<F> {
    pub id: &'static str,
    pub kind: &'static str,
    pub keep_mounted: bool,
    pub patterns: Vec<String>,
    pub title: F,
}

pub fn changes_definition(
    t: impl FnMut(&str, &[(&str, &str)]) -> String + Clone,
) -> ChangesDefinition<impl Fn(&str) -> String> {
    ChangesDefinition {
        id: CHANGES_ID,
        kind: CHANGES_KIND,
        keep_mounted: true,
        patterns: vec![format!("{PREFIX}**")],
        title: move |address: &str| {
            parse_changes_address(address).map_or_else(
                || address.to_string(),
                |target| changes_title(&target.source, &mut t.clone()),
            )
        },
    }
}

/// Resolve the title chip: foreign addresses keep their captured title.
pub fn changes_tab_title_text(
    content_id: &str,
    captured: &str,
    t: impl FnMut(&str, &[(&str, &str)]) -> String,
) -> String {
    parse_changes_address(content_id).map_or_else(
        || captured.to_string(),
        |target| changes_title(&target.source, t),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_encoded_addresses_and_rejects_extra_segments() {
        let target = ChangesTarget {
            session_id: "s/1".into(),
            source: ChangesSource::Change {
                url: "https://x/y/1?q=a b".into(),
            },
        };
        let address = changes_address(&target);
        assert_eq!(parse_changes_address(&address), Some(target));
        assert_eq!(parse_changes_address(&(address + "/extra")), None);
    }
}
