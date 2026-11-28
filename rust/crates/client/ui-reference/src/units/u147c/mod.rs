//! File and folder reference grammar and Session-scoped presence.

use std::{collections::BTreeMap, ops::Range, rc::Rc};

mod candidates;
mod dict;
mod view;
pub use candidates::{
    CandidateKind, CandidateRow, Crumb, FileCandidateInput, InsertReference,
    ReferenceCandidateValue, RowIcon, SessionCandidateInput, absolute_mention,
    add_to_chat_reference, crumbs_for, directory_value, file_candidate, parse_candidate,
    session_candidate,
};
pub use dict::{Key as CopyKey, NS, Translator, lookup as copy_lookup};
pub use view::{OpenFile, Reference};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    File,
    Folder,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Mention<'a> {
    pub span: Range<usize>,
    pub path: &'a str,
    pub label: &'a str,
}

fn whitespace(ch: char) -> bool {
    ch == '\u{feff}' || ch != '\u{85}' && ch.is_whitespace()
}

pub fn mention_path(mention: &str) -> Option<&str> {
    let path = mention.strip_prefix('@')?;
    let path = path.strip_prefix('"').unwrap_or(path);
    Some(path.strip_suffix('"').unwrap_or(path))
}

pub fn next_mention(text: &str, from: usize, kind: Kind) -> Option<Mention<'_>> {
    let mut tail = text.get(from..)?;
    while let Some(index) = tail.find('@') {
        let start = text.len() - tail.len() + index;
        tail = &tail[index + 1..];
        if text[..start]
            .chars()
            .next_back()
            .is_some_and(|ch| !whitespace(ch))
        {
            continue;
        }
        let quoted = tail.strip_prefix('"').and_then(|inside| {
            let close = inside.find(['"', '\n'])?;
            (close > 0 && inside.as_bytes()[close] == b'"').then_some(close + 2)
        });
        let length = quoted.unwrap_or_else(|| tail.find(whitespace).unwrap_or(tail.len()));
        let end = start + 1 + length;
        let raw = &text[start..end];
        tail = &text[end..];
        let raw = if raw.starts_with("@\"") {
            raw
        } else {
            raw.trim_end_matches([
                '.', ',', ';', ':', '!', '?', '，', '。', '；', '：', '！', '？',
            ])
        };
        if raw.len() == 1 {
            continue;
        }
        let path = mention_path(raw)?;
        if path.ends_with('/') != (kind == Kind::Folder) {
            continue;
        }
        let label = path
            .rsplit(['/', '\\'])
            .find(|part| !part.is_empty())
            .unwrap_or(&raw[1..]);
        return Some(Mention {
            span: start..start + raw.len(),
            path,
            label,
        });
    }
    None
}

pub fn format_mention(path: &str, kind: Kind, preserve_quote: bool) -> Option<String> {
    if path.contains(|ch: char| ch == '"' || ch.is_control()) {
        return None;
    }
    let quoted = preserve_quote || path.contains(whitespace);
    Some(match (kind, quoted) {
        (Kind::File, false) => format!("@{path}"),
        (Kind::File, true) => format!("@\"{path}\""),
        (Kind::Folder, false) => format!("@{path}/"),
        (Kind::Folder, true) => format!("@\"{path}/"),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presence {
    Present,
    Absent,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Key {
    pub session: String,
    pub path: String,
}

#[derive(Default)]
struct Entry {
    presence: Option<Presence>,
    request: Option<Rc<()>>,
}

pub struct Probe {
    pub key: Key,
    ticket: Rc<()>,
}

#[derive(Default)]
pub struct PresenceCache {
    paths: BTreeMap<Key, Entry>,
}

impl PresenceCache {
    pub fn presence(&self, key: &Key) -> Option<Presence> {
        self.paths.get(key).and_then(|entry| entry.presence)
    }

    pub fn probe(&mut self, key: &Key) -> Option<Probe> {
        let entry = self.paths.entry(key.clone()).or_default();
        if entry.presence.is_some() || entry.request.is_some() {
            return None;
        }
        let ticket = Rc::new(());
        entry.request = Some(ticket.clone());
        Some(Probe {
            key: key.clone(),
            ticket,
        })
    }

    pub fn confirm(&mut self, key: &Key) -> bool {
        self.paths
            .entry(key.clone())
            .or_default()
            .presence
            .replace(Presence::Present)
            != Some(Presence::Present)
    }

    pub fn settle(&mut self, probe: Probe, stat: Result<(), &str>) -> bool {
        let Some(entry) = self.paths.get_mut(&probe.key) else {
            return false;
        };
        if !entry
            .request
            .as_ref()
            .is_some_and(|request| Rc::ptr_eq(request, &probe.ticket))
        {
            return false;
        }
        entry.request = None;
        if entry.presence.is_some() {
            return false;
        }
        entry.presence = match stat {
            Ok(()) | Err("workspace-file/not-regular-file") => Some(Presence::Present),
            Err("workspace-file/not-found") => Some(Presence::Absent),
            Err(_) => None,
        };
        entry.presence.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn complete_mentions_preserve_quoted_paths_and_trim_sentence_punctuation() {
        let text = "mail@host @\"my docs/\" @folder/file.rs。";
        let folder = next_mention(text, 0, Kind::Folder).unwrap();
        assert_eq!(&text[folder.span], "@\"my docs/\"");
        assert_eq!(folder.label, "my docs");
        let file = next_mention(text, 0, Kind::File).unwrap();
        assert_eq!(file.path, "folder/file.rs");
        assert_eq!(
            format_mention("my docs", Kind::Folder, false).as_deref(),
            Some("@\"my docs/")
        );
        assert!(format_mention("bad\"quote", Kind::File, true).is_none());
    }

    #[test]
    fn a_newer_directory_listing_beats_a_stale_stat() {
        let mut cache = PresenceCache::default();
        let key = Key {
            session: "s".into(),
            path: "README".into(),
        };
        let probe = cache.probe(&key).unwrap();
        assert!(cache.probe(&key).is_none());
        assert!(!cache.settle(probe, Err("gateway/carrier-lost")));
        let retry = cache.probe(&key).unwrap();
        assert!(cache.confirm(&key));
        assert!(!cache.settle(retry, Err("workspace-file/not-found")));
        assert_eq!(cache.presence(&key), Some(Presence::Present));
        assert!(cache.probe(&key).is_none());
    }
}
