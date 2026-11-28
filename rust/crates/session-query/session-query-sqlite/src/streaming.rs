//! Streaming rebuild facade for the derived search index.
//!
//! The unit implementation owns the schema and query semantics. This additive
//! facade accepts lazy document iterators so a cold rebuild does not first
//! materialize a whole session corpus in Host memory; the replacement remains
//! one SQLite transaction and therefore keeps the oracle's atomicity contract.

use rusqlite::params;
use serde_json::Value;

use crate::units::u033b::{
    SearchDocument, SessionQueryError, SqliteSessionQueryIndex, sanitize_fts_text,
};

/// Facts about one streaming rebuild, for owner-side diagnostics and tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchRebuildStats {
    pub documents: usize,
    pub text_bytes: usize,
}

fn error(code: &'static str, message: impl Into<String>) -> SessionQueryError {
    SessionQueryError {
        code,
        message: message.into(),
    }
}

fn sqlite(message: &str, cause: rusqlite::Error) -> SessionQueryError {
    error("SESSION_QUERY_SQLITE", format!("{message}: {cause}"))
}

/// Atomically replace one persisted session while consuming documents lazily.
///
/// Unlike [`SqliteSessionQueryIndex::replace_persisted_session`], the caller
/// does not owe a contiguous slice. At most one decoded search document is
/// resident in this layer at a time; document production, frame decode bounds,
/// and cancellation remain with the session-persistence owner.
pub fn replace_persisted_session_streaming(
    index: &mut SqliteSessionQueryIndex,
    header: &Value,
    revision: &str,
    generation: i64,
    documents: impl IntoIterator<Item = SearchDocument>,
) -> Result<SearchRebuildStats, SessionQueryError> {
    let id = header
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| error("SESSION_QUERY_INVALID_FILTER", "session header requires id"))?;
    let tx = index
        .connection
        .transaction()
        .map_err(|cause| sqlite("begin streaming search replace", cause))?;
    tx.execute(
        "DELETE FROM persisted_docs WHERE session_id = ?",
        params![id],
    )
    .and_then(|_| tx.execute("DELETE FROM persisted_sessions WHERE id = ?", params![id]))
    .map_err(|cause| sqlite("clear persisted session", cause))?;
    tx.execute(
        "INSERT INTO persisted_sessions (id,version,created_at,cwd,parent_session,seed_length,delegation_depth,agent_preset,revision,generation) VALUES (?,?,?,?,?,?,?,?,?,?)",
        params![
            id,
            header.get("version").and_then(Value::as_i64).unwrap_or_default(),
            header.get("createdAt").and_then(Value::as_i64).unwrap_or_default(),
            header.get("cwd").and_then(Value::as_str),
            header.get("parentSession").and_then(Value::as_str),
            header.get("seedLength").and_then(Value::as_i64),
            header.get("delegationDepth").and_then(Value::as_i64),
            header.get("agentPreset").and_then(Value::as_str),
            revision,
            generation,
        ],
    )
    .map_err(|cause| sqlite("insert persisted session", cause))?;
    let mut insert = tx
        .prepare(
            "INSERT INTO persisted_docs (text,session_id,seq,type,time,surface,codepoint_length) VALUES (?,?,?,?,?,?,?)",
        )
        .map_err(|cause| sqlite("prepare persisted document insert", cause))?;
    let mut stats = SearchRebuildStats {
        documents: 0,
        text_bytes: 0,
    };
    for document in documents {
        let text = sanitize_fts_text(&document.text);
        stats.documents += 1;
        stats.text_bytes += text.len();
        let codepoint_length = text.chars().count() as i64;
        insert
            .execute(params![
                text,
                document.session_id,
                document.seq,
                document.type_name,
                document.time,
                document.surface,
                codepoint_length
            ])
            .map_err(|cause| sqlite("insert persisted document", cause))?;
    }
    drop(insert);
    tx.commit()
        .map_err(|cause| sqlite("commit streaming search replace", cause))?;
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u033b::{Config, JournalMode};
    use serde_json::json;
    use std::path::Path;

    fn document(seq: i64, text: String) -> SearchDocument {
        SearchDocument {
            session_id: "s1".into(),
            seq,
            type_name: "user/message".into(),
            time: seq,
            surface: "user".into(),
            text,
        }
    }

    #[test]
    fn streaming_replace_consumes_lazy_documents_and_commits_them() {
        let mut index = SqliteSessionQueryIndex::open(Config {
            path: Path::new(":memory:").into(),
            journal_mode: JournalMode::Wal,
            default_limit: 20,
            max_limit: 100,
            snippet_chars: 240,
        })
        .unwrap();
        let documents = (1..=300).map(|seq| document(seq, format!("needle {seq}")));
        let stats = replace_persisted_session_streaming(
            &mut index,
            &json!({"id":"s1","version":4,"createdAt":1}),
            "rev",
            1,
            documents,
        )
        .unwrap();
        assert_eq!(
            stats,
            SearchRebuildStats {
                documents: 300,
                text_bytes: 2892,
            }
        );
        let count: i64 = index
            .connection
            .query_row(
                "SELECT count(*) FROM persisted_docs WHERE session_id = 's1'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 300);
    }
}
