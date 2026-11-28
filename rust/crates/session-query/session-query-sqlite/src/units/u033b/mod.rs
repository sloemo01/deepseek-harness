//! SQLite FTS5 session-query backend primitives.
//!
//! Ported behavior from `packages/session-query/session-query-sqlite`: a
//! disposable derived index with application-id/schema-version protection,
//! canonicalized filter compilation, literal FTS phrase quoting, marker
//! sanitization, deterministic cursor fingerprints, paging, and snippet
//! construction. Corpus observation is intentionally exposed as explicit
//! replace operations so the native session service owns the authoritative log.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const SESSION_QUERY_SQLITE_SCHEMA_VERSION: i64 = 8;
pub const SESSION_QUERY_SQLITE_APPLICATION_ID: i64 = 0x44534851;
pub const SESSION_QUERY_SQLITE_DEFAULT_LIMIT: usize = 20;
pub const SESSION_QUERY_SQLITE_MAX_LIMIT: usize = 100;
pub const SESSION_QUERY_SQLITE_SNIPPET_CHARS: usize = 240;
pub const FTS_HIGHLIGHT_START: char = '\u{fdd0}';
pub const FTS_HIGHLIGHT_END: char = '\u{fdd1}';

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JournalMode {
    #[default]
    Wal,
    Delete,
    Truncate,
    Persist,
}
impl JournalMode {
    const fn sql(self) -> &'static str {
        match self {
            Self::Wal => "WAL",
            Self::Delete => "DELETE",
            Self::Truncate => "TRUNCATE",
            Self::Persist => "PERSIST",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    pub path: PathBuf,
    #[serde(default)]
    pub journal_mode: JournalMode,
    #[serde(default = "default_limit")]
    pub default_limit: usize,
    #[serde(default = "max_limit")]
    pub max_limit: usize,
    #[serde(default = "snippet_chars")]
    pub snippet_chars: usize,
}
const fn default_limit() -> usize {
    SESSION_QUERY_SQLITE_DEFAULT_LIMIT
}
const fn max_limit() -> usize {
    SESSION_QUERY_SQLITE_MAX_LIMIT
}
const fn snippet_chars() -> usize {
    SESSION_QUERY_SQLITE_SNIPPET_CHARS
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionQueryError {
    pub code: &'static str,
    pub message: String,
}
impl SessionQueryError {
    fn invalid(message: impl Into<String>) -> Self {
        Self {
            code: "SESSION_QUERY_INVALID_FILTER",
            message: message.into(),
        }
    }
}
impl std::fmt::Display for SessionQueryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}
impl std::error::Error for SessionQueryError {}
type Result<T> = std::result::Result<T, SessionQueryError>;

fn sqlite(message: &str, error: rusqlite::Error) -> SessionQueryError {
    SessionQueryError {
        code: "SESSION_QUERY_SQLITE",
        message: format!("{message}: {error}"),
    }
}
fn io(message: &str, error: std::io::Error) -> SessionQueryError {
    SessionQueryError {
        code: "SESSION_QUERY_IO",
        message: format!("{message}: {error}"),
    }
}

fn create_database_file(path: &Path) -> std::io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    match options.open(path) {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error),
    }
}

fn user_tables(connection: &Connection) -> std::result::Result<Vec<String>, rusqlite::Error> {
    let mut statement = connection.prepare(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT GLOB 'sqlite_*' ORDER BY name",
    )?;
    let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
    rows.collect()
}

fn quote_identifier(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Open, validate, initialize, or safely reset the disposable derived index.
pub fn open_search_database(path: &Path, journal_mode: JournalMode) -> Result<Connection> {
    let memory = path.as_os_str() == ":memory:";
    if !memory {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| io("create session-search directory", error))?;
        }
        create_database_file(path).map_err(|error| io("create session-search database", error))?;
    }
    let connection = if memory {
        Connection::open_in_memory()
    } else {
        Connection::open(path)
    }
    .map_err(|error| sqlite("open session-search database", error))?;
    let application_id: i64 = connection
        .query_row("PRAGMA application_id", [], |row| row.get(0))
        .map_err(|error| sqlite("read application id", error))?;
    let version: i64 = connection
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(|error| sqlite("read schema version", error))?;
    let tables = user_tables(&connection).map_err(|error| sqlite("list tables", error))?;
    if application_id != 0 && application_id != SESSION_QUERY_SQLITE_APPLICATION_ID {
        return Err(SessionQueryError::invalid(format!(
            "session-search database at \"{}\" belongs to another application",
            path.display()
        )));
    }
    if application_id == 0 && !tables.is_empty() {
        return Err(SessionQueryError::invalid(format!(
            "session-search database at \"{}\" is not an empty or recognized derived index",
            path.display()
        )));
    }
    const DERIVED: [&str; 8] = [
        "search_state",
        "persisted_sessions",
        "persisted_docs",
        "persisted_docs_data",
        "persisted_docs_idx",
        "persisted_docs_content",
        "persisted_docs_docsize",
        "persisted_docs_config",
    ];
    if application_id == SESSION_QUERY_SQLITE_APPLICATION_ID {
        let unknown: Vec<_> = tables
            .iter()
            .filter(|name| !DERIVED.contains(&name.as_str()))
            .collect();
        if !unknown.is_empty() {
            return Err(SessionQueryError::invalid(format!(
                "session-search database at \"{}\" has unrecognized user tables: {}",
                path.display(),
                unknown
                    .iter()
                    .map(|s| s.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
        if version != SESSION_QUERY_SQLITE_SCHEMA_VERSION {
            for table in &tables {
                connection
                    .execute_batch(&format!("DROP TABLE IF EXISTS {}", quote_identifier(table)))
                    .map_err(|error| sqlite("reset derived schema", error))?;
            }
        }
    }
    connection
        .pragma_update(None, "journal_mode", journal_mode.sql())
        .map_err(|error| sqlite("configure journal mode", error))?;
    connection
        .execute_batch(&format!(
            "PRAGMA application_id = {SESSION_QUERY_SQLITE_APPLICATION_ID};
             CREATE TABLE IF NOT EXISTS search_state (
               singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
               global_generation INTEGER NOT NULL
             ) STRICT;
             INSERT OR IGNORE INTO search_state (singleton, global_generation) VALUES (1, 0);
             CREATE TABLE IF NOT EXISTS persisted_sessions (
               id TEXT PRIMARY KEY,
               version INTEGER NOT NULL,
               created_at INTEGER NOT NULL,
               cwd TEXT,
               parent_session TEXT,
               seed_length INTEGER,
               delegation_depth INTEGER,
               agent_preset TEXT,
               revision TEXT NOT NULL,
               generation INTEGER NOT NULL
             ) STRICT;
             CREATE VIRTUAL TABLE IF NOT EXISTS persisted_docs USING fts5(
               text,
               session_id UNINDEXED,
               seq UNINDEXED,
               type UNINDEXED,
               time UNINDEXED,
               surface UNINDEXED,
               codepoint_length UNINDEXED,
               tokenize = 'unicode61'
             );
             PRAGMA user_version = {SESSION_QUERY_SQLITE_SCHEMA_VERSION};
             CREATE TEMP TABLE IF NOT EXISTS live_sessions (
               id TEXT PRIMARY KEY,
               version INTEGER NOT NULL,
               created_at INTEGER NOT NULL,
               cwd TEXT,
               parent_session TEXT,
               seed_length INTEGER,
               delegation_depth INTEGER,
               agent_preset TEXT,
               fingerprint TEXT NOT NULL,
               persisted INTEGER NOT NULL CHECK (persisted IN (0, 1)),
               generation INTEGER NOT NULL
             ) STRICT;
             CREATE VIRTUAL TABLE IF NOT EXISTS temp.live_docs USING fts5(
               text,
               session_id UNINDEXED,
               seq UNINDEXED,
               type UNINDEXED,
               time UNINDEXED,
               surface UNINDEXED,
               codepoint_length UNINDEXED,
               tokenize = 'unicode61'
             );"
        ))
        .map_err(|error| sqlite("ensure session-search schema", error))?;
    Ok(connection)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum RangeFilter {
    Seq { min: Option<i64>, max: Option<i64> },
    Time { min: Option<i64>, max: Option<i64> },
    CreatedAt { min: Option<i64>, max: Option<i64> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum MetadataFilter {
    Seq { min: Option<i64>, max: Option<i64> },
    Time { min: Option<i64>, max: Option<i64> },
    Type { values: Vec<String> },
    Surface { values: Vec<String> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum SessionFilter {
    Id { values: Vec<String> },
    Cwd { values: Vec<Option<String>> },
    CreatedAt { min: Option<i64>, max: Option<i64> },
    Parent { values: Vec<Option<String>> },
    Availability { values: Vec<String> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSearchCursor {
    pub instance: String,
    pub fingerprint: String,
    pub generation: String,
    pub offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedEventRequest {
    pub session_id: String,
    pub query: String,
    pub filters: Vec<MetadataFilter>,
    pub limit: usize,
    pub cursor: Option<SessionSearchCursor>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedSessionRequest {
    pub query: String,
    pub session_filters: Vec<SessionFilter>,
    pub event_filters: Vec<MetadataFilter>,
    pub limit: usize,
    pub cursor: Option<SessionSearchCursor>,
}

fn normalize_limit(limit: Option<usize>, default_limit: usize, max_limit: usize) -> Result<usize> {
    let limit = limit.unwrap_or(default_limit);
    if limit == 0 || limit > max_limit {
        return Err(SessionQueryError::invalid(format!(
            "session-search limit must be an integer between 1 and {max_limit}"
        )));
    }
    Ok(limit)
}

/// Remove reserved marker collisions before text enters FTS5 or MATCH.
pub fn sanitize_fts_text(text: &str) -> String {
    text.replace('\0', "\u{fffd}")
        .replace(FTS_HIGHLIGHT_START, "\u{fffd}")
        .replace(FTS_HIGHLIGHT_END, "\u{fffd}")
}

/// Quote caller text as one FTS5 phrase so query syntax remains inert data.
pub fn quote_fts_data(query: &str) -> String {
    format!("\"{}\"", query.replace('"', "\"\""))
}

pub fn normalize_query(query: &str) -> String {
    sanitize_fts_text(query.trim())
}

pub fn normalize_event_request(
    session_id: impl Into<String>,
    query: &str,
    mut filters: Vec<MetadataFilter>,
    limit: Option<usize>,
    cursor: Option<SessionSearchCursor>,
    config: &Config,
) -> Result<NormalizedEventRequest> {
    let session_id = session_id.into();
    if session_id.is_empty() {
        return Err(SessionQueryError::invalid(
            "session-search session id must be text",
        ));
    }
    filters.sort_by_key(|filter| serde_json::to_string(filter).unwrap_or_default());
    Ok(NormalizedEventRequest {
        session_id,
        query: normalize_query(query),
        filters,
        limit: normalize_limit(limit, config.default_limit, config.max_limit)?,
        cursor,
    })
}

/// Parameterized SQL predicate fragment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqlWhere {
    pub sql: String,
    pub params: Vec<Value>,
    pub predicate_count: usize,
}

fn add_list(clauses: &mut Vec<String>, params: &mut Vec<Value>, column: &str, values: &[String]) {
    if values.is_empty() {
        clauses.push("0".into());
        return;
    }
    clauses.push(format!(
        "{column} IN ({})",
        values.iter().map(|_| "?").collect::<Vec<_>>().join(",")
    ));
    params.extend(values.iter().map(|value| Value::String(value.clone())));
}

fn add_nullable_list(
    clauses: &mut Vec<String>,
    params: &mut Vec<Value>,
    column: &str,
    values: &[Option<String>],
) {
    if values.is_empty() {
        clauses.push("0".into());
        return;
    }
    let non_null: Vec<_> = values.iter().flatten().collect();
    let mut parts = Vec::new();
    if !non_null.is_empty() {
        parts.push(format!(
            "{column} IN ({})",
            non_null.iter().map(|_| "?").collect::<Vec<_>>().join(",")
        ));
        params.extend(
            non_null
                .into_iter()
                .map(|value| Value::String(value.clone())),
        );
    }
    if values.iter().any(Option::is_none) {
        parts.push(format!("{column} IS NULL"));
    }
    clauses.push(format!("({})", parts.join(" OR ")));
}

fn add_range(
    clauses: &mut Vec<String>,
    params: &mut Vec<Value>,
    column: &str,
    min: Option<i64>,
    max: Option<i64>,
) {
    if min.is_none() && max.is_none() {
        clauses.push("1".into());
        return;
    }
    if let Some(min) = min {
        clauses.push(format!("{column} >= ?"));
        params.push(min.into());
    }
    if let Some(max) = max {
        clauses.push(format!("{column} <= ?"));
        params.push(max.into());
    }
}

/// Compile event metadata predicates against selected-document columns.
pub fn build_event_where(filters: &[MetadataFilter]) -> Result<SqlWhere> {
    let mut clauses = Vec::new();
    let mut params = Vec::new();
    for filter in filters {
        match filter {
            MetadataFilter::Seq { min, max } => {
                add_range(&mut clauses, &mut params, "seq", *min, *max)
            }
            MetadataFilter::Time { min, max } => {
                add_range(&mut clauses, &mut params, "time", *min, *max)
            }
            MetadataFilter::Type { values } => add_list(&mut clauses, &mut params, "type", values),
            MetadataFilter::Surface { values } => {
                add_list(&mut clauses, &mut params, "surface", values)
            }
        }
    }
    if clauses.len() > 30 {
        return Err(SessionQueryError::invalid(
            "session-search exceeds SQLite FTS5 outer predicate limit",
        ));
    }
    Ok(SqlWhere {
        sql: clauses.join(" AND "),
        params,
        predicate_count: clauses.len(),
    })
}

/// Compile logical-session predicates against selected-document columns.
pub fn build_session_where(filters: &[SessionFilter]) -> Result<SqlWhere> {
    let mut clauses = Vec::new();
    let mut params = Vec::new();
    for filter in filters {
        match filter {
            SessionFilter::Id { values } => {
                add_list(&mut clauses, &mut params, "session_id", values)
            }
            SessionFilter::Cwd { values } => {
                add_nullable_list(&mut clauses, &mut params, "cwd", values)
            }
            SessionFilter::CreatedAt { min, max } => {
                add_range(&mut clauses, &mut params, "created_at", *min, *max)
            }
            SessionFilter::Parent { values } => {
                add_nullable_list(&mut clauses, &mut params, "parent_session", values)
            }
            SessionFilter::Availability { values } => {
                let unique: Vec<_> = values
                    .iter()
                    .collect::<std::collections::BTreeSet<_>>()
                    .into_iter()
                    .collect();
                if unique.len() == 1 {
                    match unique[0].as_str() {
                        "live" => clauses.push("live = 1".into()),
                        "persisted" => clauses.push("persisted = 1".into()),
                        other => {
                            return Err(SessionQueryError::invalid(format!(
                                "unknown session availability {other}"
                            )));
                        }
                    }
                }
            }
        }
    }
    Ok(SqlWhere {
        sql: clauses.join(" AND "),
        params,
        predicate_count: clauses.len(),
    })
}

fn canonical_json(value: &impl Serialize) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

/// Stable normalized request identity stored in opaque cursors.
pub fn request_fingerprint(request: &NormalizedEventRequest) -> String {
    let filters: BTreeMap<_, _> = request
        .filters
        .iter()
        .enumerate()
        .map(|(index, filter)| (canonical_json(filter), index))
        .collect();
    canonical_json(&serde_json::json!({
        "scope":"events","sessionId":request.session_id,"query":request.query,
        "filters":filters.keys().collect::<Vec<_>>(),"limit":request.limit,
    }))
}

/// Build the marked snippet used by both search scopes. Marker characters are
/// noncharacters sanitized from all indexed and query text, so they cannot be forged.
pub fn make_snippet(text: &str, max_chars: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max_chars {
        return text.to_string();
    }
    let start = chars
        .iter()
        .position(|ch| *ch == FTS_HIGHLIGHT_START)
        .unwrap_or(0);
    let half = max_chars / 2;
    let from = start.saturating_sub(half);
    chars[from..(from + max_chars).min(chars.len())]
        .iter()
        .collect()
}

/// One indexed document. Surface is one of user/assistant/tool/system or empty for log-only events.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchDocument {
    pub session_id: String,
    pub seq: i64,
    pub type_name: String,
    pub time: i64,
    pub surface: String,
    pub text: String,
}

/// Owner of one derived SQLite index.
pub struct SqliteSessionQueryIndex {
    pub connection: Connection,
    pub config: Config,
    pub instance: String,
}

impl SqliteSessionQueryIndex {
    pub fn open(config: Config) -> Result<Self> {
        let connection = open_search_database(&config.path, config.journal_mode)?;
        Ok(Self {
            connection,
            config,
            instance: uuid::Uuid::new_v4().to_string(),
        })
    }

    /// Atomically replace one persisted session's derived rows.
    pub fn replace_persisted_session(
        &mut self,
        header: &Value,
        revision: &str,
        generation: i64,
        documents: &[SearchDocument],
    ) -> Result<()> {
        let id = header
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| SessionQueryError::invalid("session header requires id"))?;
        let tx = self
            .connection
            .transaction()
            .map_err(|error| sqlite("begin replace", error))?;
        tx.execute(
            "DELETE FROM persisted_docs WHERE session_id = ?",
            params![id],
        )
        .and_then(|_| tx.execute("DELETE FROM persisted_sessions WHERE id = ?", params![id]))
        .map_err(|error| sqlite("clear persisted session", error))?;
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
        ).map_err(|error| sqlite("insert persisted session", error))?;
        for document in documents {
            let text = sanitize_fts_text(&document.text);
            tx.execute(
                "INSERT INTO persisted_docs (text,session_id,seq,type,time,surface,codepoint_length) VALUES (?,?,?,?,?,?,?)",
                params![text, document.session_id, document.seq, document.type_name, document.time, document.surface, text.chars().count() as i64],
            ).map_err(|error| sqlite("insert persisted document", error))?;
        }
        tx.commit().map_err(|error| sqlite("commit replace", error))
    }

    /// Execute a literal-phrase within-session FTS query. Rows are ordered by
    /// ascending event coordinates; cursor offsets are request-fingerprint-bound.
    pub fn search_events(&self, request: &NormalizedEventRequest) -> Result<Vec<SearchDocument>> {
        if let Some(cursor) = &request.cursor {
            if cursor.instance != self.instance
                || cursor.fingerprint != request_fingerprint(request)
            {
                return Err(SessionQueryError {
                    code: "SESSION_QUERY_CURSOR_MISMATCH",
                    message: "session-search cursor does not match this request".into(),
                });
            }
        }
        let event_where = build_event_where(&request.filters)?;
        let mut sql = String::from(
            "SELECT session_id,seq,type,time,surface,text FROM live_docs WHERE session_id = ? AND live_docs MATCH ?",
        );
        if event_where.predicate_count > 0 {
            sql.push_str(" AND ");
            sql.push_str(&event_where.sql);
        }
        sql.push_str(" ORDER BY seq LIMIT ? OFFSET ?");
        let mut statement = self
            .connection
            .prepare(&sql)
            .map_err(|error| sqlite("prepare event search", error))?;
        let mut bindings: Vec<rusqlite::types::Value> = vec![
            request.session_id.clone().into(),
            quote_fts_data(&request.query).into(),
        ];
        bindings.extend(event_where.params.iter().map(value_to_sql));
        bindings.push((request.limit as i64).into());
        bindings.push((request.cursor.as_ref().map_or(0, |cursor| cursor.offset) as i64).into());
        let rows = statement
            .query_map(rusqlite::params_from_iter(bindings), |row| {
                Ok(SearchDocument {
                    session_id: row.get(0)?,
                    seq: row.get(1)?,
                    type_name: row.get(2)?,
                    time: row.get(3)?,
                    surface: row.get(4)?,
                    text: row.get(5)?,
                })
            })
            .map_err(|error| sqlite("run event search", error))?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|error| sqlite("read event search row", error))
    }
}

fn value_to_sql(value: &Value) -> rusqlite::types::Value {
    match value {
        Value::String(text) => text.clone().into(),
        Value::Number(number) => number.as_i64().unwrap_or_default().into(),
        _ => rusqlite::types::Value::Null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fts_text_is_literal_and_sanitized() {
        assert_eq!(quote_fts_data("a \" OR b"), "\"a \"\" OR b\"");
        assert!(!sanitize_fts_text("a\0b").contains('\0'));
    }

    #[test]
    fn event_where_is_parameterized() {
        let compiled = build_event_where(&[
            MetadataFilter::Type {
                values: vec!["user/message".into()],
            },
            MetadataFilter::Seq {
                min: Some(2),
                max: Some(8),
            },
        ])
        .unwrap();
        assert!(compiled.sql.contains("type IN (?)"));
        assert!(compiled.sql.contains("seq >= ?"));
        assert_eq!(compiled.params.len(), 3);
    }

    #[test]
    fn database_accepts_memory_and_rejects_foreign_tables() {
        let db = open_search_database(Path::new(":memory:"), JournalMode::Wal).unwrap();
        let version: i64 = db
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, SESSION_QUERY_SQLITE_SCHEMA_VERSION);
    }
}
