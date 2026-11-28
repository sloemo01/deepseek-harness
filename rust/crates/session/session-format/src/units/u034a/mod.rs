//! Pure Session format migration machinery (`u034a`).
//!
//! This unit is the Rust implementation of
//! `packages/session/session-format`: lossless durable JSON helpers,
//! adjacent migration planning, streaming event/run composition, and the
//! build-static physical codec catalog.  The crate root owns the small
//! filename/generation facade; this module owns the behavioral migration
//! engine used by the versioned format crates and JSONL persistence.

use crate::SessionFormatError;
use crate::generation::SessionFormatRecovery;
use dsh_core::ids::MAX_SAFE_INTEGER;
use dsh_prelude::serde_json::{Map, Value};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

/// Lossless JSON object admitted at the durable Session boundary.
pub type SessionFormatJsonObject = Map<String, Value>;
/// Logical Session metadata shared by supported historical and current formats.
pub type SessionFormatHeader = SessionFormatJsonObject;
/// One decoded logical Session event. Physical codecs preserve unknown fields.
pub type SessionFormatEvent = SessionFormatJsonObject;

/// One detached complete logical Session artifact.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionFormatArtifact {
    pub header: SessionFormatHeader,
    /// Exact inherited prefix length, available only after a body read.
    pub inherited_event_count: u64,
    pub events: Vec<SessionFormatEvent>,
}

/// Test whether a value is a non-null, non-array object.
pub fn is_session_format_json_object(value: &Value) -> bool {
    value.is_object()
}

fn numeric_integer(value: &Value) -> Option<i128> {
    match value {
        Value::Number(number) => {
            if let Some(value) = number.as_u64() {
                Some(i128::from(value))
            } else if let Some(value) = number.as_i64() {
                Some(i128::from(value))
            } else {
                let value = number.as_f64()?;
                if value.fract() == 0.0 && value.is_finite() {
                    Some(value as i128)
                } else {
                    None
                }
            }
        }
        _ => None,
    }
}

/// Require a non-negative safe integer without JSON-unstable negative zero.
pub fn session_format_count(value: &Value, label: &str) -> Result<u64, SessionFormatError> {
    // serde_json cannot represent negative zero as an integer, but a decoded
    // floating `-0.0` can still appear for a lexical `-0` in permissive paths.
    if matches!(value, Value::Number(n) if n.as_f64() == Some(0.0) && n.as_f64().is_some_and(|v| v.is_sign_negative()) && n.as_i64().is_none() && n.as_u64().is_none())
    {
        return Err(SessionFormatError::Format(format!(
            "{label} must be a non-negative safe integer"
        )));
    }
    let Some(integer) = numeric_integer(value) else {
        return Err(SessionFormatError::Format(format!(
            "{label} must be a non-negative safe integer"
        )));
    };
    if integer < 0 || integer > i128::from(MAX_SAFE_INTEGER) {
        return Err(SessionFormatError::Format(format!(
            "{label} must be a non-negative safe integer"
        )));
    }
    Ok(integer as u64)
}

/// Require a safe integer without JSON-unstable negative zero.
pub fn session_format_safe_integer(value: &Value, label: &str) -> Result<i64, SessionFormatError> {
    if matches!(value, Value::Number(n) if n.as_f64() == Some(0.0) && n.as_f64().is_some_and(|v| v.is_sign_negative()) && n.as_i64().is_none() && n.as_u64().is_none())
    {
        return Err(SessionFormatError::Format(format!(
            "{label} must be a safe integer"
        )));
    }
    let Some(integer) = numeric_integer(value) else {
        return Err(SessionFormatError::Format(format!(
            "{label} must be a safe integer"
        )));
    };
    if integer < -(i128::from(MAX_SAFE_INTEGER)) || integer > i128::from(MAX_SAFE_INTEGER) {
        return Err(SessionFormatError::Format(format!(
            "{label} must be a safe integer"
        )));
    }
    Ok(integer as i64)
}

/// Require a non-negative integral format version.
pub fn session_format_version(value: &Value, label: &str) -> Result<u64, SessionFormatError> {
    session_format_count(value, label)
}

/// Read only the version required for directional dispatch.
pub fn inspect_session_format_version(header_value: &Value) -> Result<u64, SessionFormatError> {
    let Some(object) = header_value.as_object() else {
        return Err(SessionFormatError::Format(
            "Session header must be a JSON object".into(),
        ));
    };
    session_format_version(
        object.get("version").unwrap_or(&Value::Null),
        "Session format version",
    )
}

/// Detach a caller-supplied lossless JSON value.
///
/// Rust's `serde_json::Value` is already detached and cannot contain
/// `undefined`, NaN, infinity, or non-string object keys, so cloning is the
/// exact snapshot operation at this typed boundary.
pub fn snapshot_session_format_json(
    value: &Value,
    _label: &str,
) -> Result<Value, SessionFormatError> {
    Ok(value.clone())
}

/// Snapshot one logical header without inspecting an event body.
pub fn snapshot_session_format_header(
    header: &SessionFormatHeader,
    label: &str,
) -> Result<SessionFormatHeader, SessionFormatError> {
    let snapshot = header.clone();
    inspect_session_format_version(&Value::Object(snapshot.clone()))?;
    if !snapshot.get("id").is_some_and(Value::is_string) {
        return Err(SessionFormatError::Format(format!(
            "{label} id must be a string"
        )));
    }
    session_format_count(
        snapshot.get("createdAt").unwrap_or(&Value::Null),
        &format!("{label} createdAt"),
    )?;
    if !snapshot.get("isSeeded").is_some_and(Value::is_boolean) {
        return Err(SessionFormatError::Format(format!(
            "{label} isSeeded must be a boolean"
        )));
    }
    session_format_count(
        snapshot.get("delegationDepth").unwrap_or(&Value::Null),
        &format!("{label} delegationDepth"),
    )?;
    Ok(snapshot)
}

/// Construct the unsupported-migration refusal distinguished by the catalog.
pub fn unsupported_migration(message: impl Into<String>) -> SessionFormatError {
    SessionFormatError::UnsupportedMigration(message.into())
}

fn error_detail(error: &SessionFormatError) -> String {
    error.to_string()
}

fn throw_unsupported_refusal(
    migration_name: &str,
    from_version: u64,
    error: SessionFormatError,
    subject: &str,
) -> SessionFormatError {
    if matches!(error, SessionFormatError::UnsupportedMigration(_)) {
        error
    } else {
        unsupported_migration(format!(
            "{migration_name} refuses this format v{from_version} {subject}: {}",
            error_detail(&error)
        ))
    }
}

/// Narrow cross-format view of the packed Assistant chunk rows introduced by
/// released v0/v1 physical codecs. The v1-to-v2 migration consumes this
/// representation directly so compact streams are never expanded and repacked.
#[derive(Debug, Clone, PartialEq)]
pub struct ReleasedAssistantChunkRunView {
    pub turn: u64,
    pub step: u64,
    pub first_seq: u64,
    pub last_seq: u64,
    pub last_time: i64,
    pub stream: SessionFormatJsonObject,
}

/// A codec-owned compact run that adjacent migrations may consume without expanding.
pub trait SessionFormatEventRun: fmt::Debug + Send {
    fn run_type(&self) -> &str;
    fn first_seq(&self) -> u64;
    fn event_count(&self) -> u64;
    fn expand(&self) -> Vec<SessionFormatEvent>;

    /// Expose the packed Assistant-row representation when this run uses it.
    /// Implementations outside this narrow codec contract return `None`.
    fn released_assistant_chunk_run(&self) -> Option<ReleasedAssistantChunkRunView> {
        None
    }
}

/// One item synchronously emitted through a migration pipeline.
#[derive(Debug)]
pub enum SessionFormatEmitted {
    Event(SessionFormatEvent),
    Run(Box<dyn SessionFormatEventRun>),
}

/// Synchronous output channel owned by a compiled migration stream.
pub trait SessionFormatMigrationContext {
    fn emit_event(&mut self, event: SessionFormatEvent);
    fn emit_run(&mut self, run: Box<dyn SessionFormatEventRun>);

    fn emit(&mut self, item: SessionFormatEmitted) {
        match item {
            SessionFormatEmitted::Event(event) => self.emit_event(event),
            SessionFormatEmitted::Run(run) => self.emit_run(run),
        }
    }
}

/// Migration output context that expands compact runs into retained events.
#[derive(Debug, Default)]
pub struct SessionFormatEventCollector {
    pub values: Vec<SessionFormatEvent>,
}

impl SessionFormatMigrationContext for SessionFormatEventCollector {
    fn emit_event(&mut self, event: SessionFormatEvent) {
        self.values.push(event);
    }

    fn emit_run(&mut self, run: Box<dyn SessionFormatEventRun>) {
        self.values.extend(run.expand());
    }
}

/// Context used inside the pipeline. It retains compact runs so a downstream
/// stage that recognizes them can avoid artifact-sized intermediate arrays.
#[derive(Default)]
pub struct SessionFormatEmissionBuffer {
    pub values: Vec<SessionFormatEmitted>,
}

impl fmt::Debug for SessionFormatEmissionBuffer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionFormatEmissionBuffer")
            .field("len", &self.values.len())
            .finish()
    }
}

impl SessionFormatMigrationContext for SessionFormatEmissionBuffer {
    fn emit_event(&mut self, event: SessionFormatEvent) {
        self.values.push(SessionFormatEmitted::Event(event));
    }

    fn emit_run(&mut self, run: Box<dyn SessionFormatEventRun>) {
        self.values.push(SessionFormatEmitted::Run(run));
    }
}

/// Headers and inherited cut supplied when one adjacent body stage is created.
pub struct SessionFormatMigrationStageInput {
    pub source_header: SessionFormatHeader,
    pub target_header: SessionFormatHeader,
    pub source_inherited_event_count: Option<u64>,
    pub source_kind: SessionFormatMigrationSourceKind,
}

/// Whether an edge consumes physical decode output or transformed prior output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionFormatMigrationSourceKind {
    Decoded,
    Transformed,
}

/// Stateful adjacent migration stage used by streaming persistence restores.
pub trait SessionFormatMigrationStage: Send {
    /// Target inherited cut when it is unchanged and known before EOF.
    fn header_inherited_event_count(&self) -> Option<u64>;
    fn transform_event(
        &mut self,
        event: SessionFormatEvent,
        context: &mut dyn SessionFormatMigrationContext,
    ) -> Result<(), SessionFormatError>;
    fn transform_run(
        &mut self,
        run: Box<dyn SessionFormatEventRun>,
        context: &mut dyn SessionFormatMigrationContext,
    ) -> Result<(), SessionFormatError> {
        for event in run.expand() {
            self.transform_event(event, context)?;
        }
        Ok(())
    }
    fn finish(
        &mut self,
        context: &mut dyn SessionFormatMigrationContext,
    ) -> Result<u64, SessionFormatError>;
}

/// One independently maintained adjacent streaming migration.
pub trait SessionFormatMigration: Send + Sync {
    fn name(&self) -> &str;
    fn from_version(&self) -> u64;
    fn to_version(&self) -> u64;
    fn migrate_header(
        &self,
        header: &SessionFormatHeader,
    ) -> Result<SessionFormatHeader, SessionFormatError>;
    fn create_stage(
        &self,
        input: SessionFormatMigrationStageInput,
    ) -> Result<Box<dyn SessionFormatMigrationStage>, SessionFormatError>;
    fn validate_target_header(
        &self,
        header: &SessionFormatHeader,
    ) -> Result<(), SessionFormatError>;
}

/// Validate one adjacent migration declaration.
pub fn validate_migration_declaration(
    migration: &dyn SessionFormatMigration,
) -> Result<(), SessionFormatError> {
    if migration.name().is_empty() {
        return Err(SessionFormatError::EmptyMigrationName);
    }
    if migration.from_version() > MAX_SAFE_INTEGER {
        return Err(SessionFormatError::InvalidVersion {
            subject: format!("{} fromVersion", migration.name()),
            value: migration.from_version(),
        });
    }
    if migration.to_version() > MAX_SAFE_INTEGER {
        return Err(SessionFormatError::InvalidVersion {
            subject: format!("{} toVersion", migration.name()),
            value: migration.to_version(),
        });
    }
    if migration.to_version() != migration.from_version() + 1 {
        return Err(SessionFormatError::NonAdjacentMigration {
            name: migration.name().into(),
            from: migration.from_version(),
            to: migration.to_version(),
            expected_to: migration.from_version() + 1,
        });
    }
    Ok(())
}

type RestoreCurrentHeaderFn = Arc<
    dyn Fn(SessionFormatHeader) -> Result<SessionFormatHeader, SessionFormatError> + Send + Sync,
>;

/// Pure adjacent planner and streaming migration compiler.
pub struct BehavioralSessionFormatChain {
    current_version: u64,
    migrations: Vec<Arc<dyn SessionFormatMigration>>,
    restore_current_header: RestoreCurrentHeaderFn,
}

impl fmt::Debug for BehavioralSessionFormatChain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BehavioralSessionFormatChain")
            .field("current_version", &self.current_version)
            .field("migration_count", &self.migrations.len())
            .finish()
    }
}

impl BehavioralSessionFormatChain {
    /// Compile a unique, complete adjacent migration chain.
    pub fn new(
        current_version: u64,
        migrations: Vec<Arc<dyn SessionFormatMigration>>,
        restore_current_header: RestoreCurrentHeaderFn,
    ) -> Result<Self, SessionFormatError> {
        if current_version > MAX_SAFE_INTEGER {
            return Err(SessionFormatError::InvalidVersion {
                subject: "current Session format version".into(),
                value: current_version,
            });
        }
        let mut by_from: HashMap<u64, Arc<dyn SessionFormatMigration>> = HashMap::new();
        let mut names = HashSet::new();
        for candidate in migrations {
            validate_migration_declaration(candidate.as_ref())?;
            if by_from.contains_key(&candidate.from_version()) {
                return Err(SessionFormatError::DuplicateMigration {
                    from: candidate.from_version(),
                    to: candidate.to_version(),
                });
            }
            if !names.insert(candidate.name().to_owned()) {
                return Err(SessionFormatError::DuplicateMigrationName(
                    candidate.name().into(),
                ));
            }
            by_from.insert(candidate.from_version(), candidate);
        }

        let mut ordered = Vec::with_capacity(current_version as usize);
        for version in 0..current_version {
            let Some(migration) = by_from.remove(&version) else {
                return Err(unsupported_migration(format!(
                    "Session migration v{}->v{} is missing",
                    version,
                    version + 1
                )));
            };
            ordered.push(migration);
        }
        if let Some((invalid, _)) = by_from.iter().next() {
            return Err(SessionFormatError::OrphanMigration {
                from: *invalid,
                current: current_version,
            });
        }
        Ok(Self {
            current_version,
            migrations: ordered,
            restore_current_header,
        })
    }

    pub fn current_version(&self) -> u64 {
        self.current_version
    }

    fn validate_stored_version(&self, version: u64) -> Result<(), SessionFormatError> {
        session_format_version(&Value::from(version), "stored Session format version")?;
        if version > self.current_version {
            return Err(unsupported_migration(format!(
                "stored Session uses newer format v{version}; this build writes v{}",
                self.current_version
            )));
        }
        Ok(())
    }

    fn plan(
        &self,
        from_version: u64,
    ) -> Result<&[Arc<dyn SessionFormatMigration>], SessionFormatError> {
        self.validate_stored_version(from_version)?;
        Ok(&self.migrations[from_version as usize..])
    }

    fn header_version(header: &SessionFormatHeader) -> Result<u64, SessionFormatError> {
        inspect_session_format_version(&Value::Object(header.clone()))
    }

    fn advance_header(
        &self,
        migration: &Arc<dyn SessionFormatMigration>,
        source: &SessionFormatHeader,
    ) -> Result<SessionFormatHeader, SessionFormatError> {
        let input =
            snapshot_session_format_header(source, &format!("{} header input", migration.name()))?;
        let target = migration.migrate_header(&input).map_err(|error| {
            throw_unsupported_refusal(
                migration.name(),
                migration.from_version(),
                error,
                "Session header",
            )
        })?;
        let current = snapshot_session_format_header(
            &target,
            &format!("{} header output", migration.name()),
        )?;
        if Self::header_version(&current)? != migration.to_version() {
            return Err(SessionFormatError::Format(format!(
                "{} header returned v{}; expected v{}",
                migration.name(),
                Self::header_version(&current)?,
                migration.to_version()
            )));
        }
        migration
            .validate_target_header(&current)
            .map_err(|error| {
                throw_unsupported_refusal(
                    migration.name(),
                    migration.from_version(),
                    error,
                    "Session header",
                )
            })?;
        Ok(current)
    }

    /// Convert only a supported header to the current logical representation.
    pub fn migrate_header(
        &self,
        source: &SessionFormatHeader,
    ) -> Result<SessionFormatHeader, SessionFormatError> {
        let mut current = snapshot_session_format_header(source, "stored Session header")?;
        let version = Self::header_version(&current)?;
        for migration in self.plan(version)?.iter() {
            current = self.advance_header(migration, &current)?;
        }
        current = snapshot_session_format_header(
            &(self.restore_current_header)(current)?,
            "current Session header restoration",
        )?;
        if Self::header_version(&current)? != self.current_version {
            return Err(SessionFormatError::Format(format!(
                "current Session header restorer returned v{}; expected v{}",
                Self::header_version(&current)?,
                self.current_version
            )));
        }
        Ok(current)
    }

    /// Compile the complete migration stage chain for one decoded source artifact.
    pub fn create_stream(
        &self,
        source_header: &SessionFormatHeader,
        source_cut: Option<u64>,
    ) -> Result<SessionFormatMigrationStream, SessionFormatError> {
        let validated_source_cut = source_cut
            .map(|cut| session_format_count(&Value::from(cut), "Session inherited event count"))
            .transpose()?;
        let mut header = source_header.clone();
        let mut inherited_event_count = validated_source_cut;
        let version = Self::header_version(&header)?;
        let plan = self.plan(version)?.to_vec();
        let mut stages = Vec::with_capacity(plan.len());
        for (index, migration) in plan.iter().enumerate() {
            let target_header = self.advance_header(migration, &header)?;
            let stage = migration
                .create_stage(SessionFormatMigrationStageInput {
                    source_header: header.clone(),
                    target_header: target_header.clone(),
                    source_inherited_event_count: inherited_event_count,
                    source_kind: if index == 0 {
                        SessionFormatMigrationSourceKind::Decoded
                    } else {
                        SessionFormatMigrationSourceKind::Transformed
                    },
                })
                .map_err(|error| {
                    throw_unsupported_refusal(
                        migration.name(),
                        migration.from_version(),
                        error,
                        "Session",
                    )
                })?;
            stages.push(CompiledMigrationStage {
                migration: migration.clone(),
                stage: RefCell::new(stage),
            });
            header = target_header;
            inherited_event_count = stages
                .last()
                .and_then(|entry| entry.stage.borrow().header_inherited_event_count());
        }
        Ok(SessionFormatMigrationStream {
            header,
            source_inherited_event_count: validated_source_cut,
            stages,
            output: SessionFormatEmissionBuffer::default(),
        })
    }
}

struct CompiledMigrationStage {
    migration: Arc<dyn SessionFormatMigration>,
    stage: RefCell<Box<dyn SessionFormatMigrationStage>>,
}

/// One composed migration chain that emits settled current events.
pub struct SessionFormatMigrationStream {
    header: SessionFormatHeader,
    source_inherited_event_count: Option<u64>,
    stages: Vec<CompiledMigrationStage>,
    output: SessionFormatEmissionBuffer,
}

impl fmt::Debug for SessionFormatMigrationStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionFormatMigrationStream")
            .field("header", &self.header)
            .field("stages", &self.stages.len())
            .field("output_len", &self.output.values.len())
            .finish()
    }
}

impl SessionFormatMigrationStream {
    pub fn header(&self) -> &SessionFormatHeader {
        &self.header
    }

    /// Output emitted so far. Runs remain compact until the artifact boundary.
    pub fn output(&self) -> &[SessionFormatEmitted] {
        &self.output.values
    }

    pub fn take_output(&mut self) -> Vec<SessionFormatEmitted> {
        std::mem::take(&mut self.output.values)
    }

    fn propagate_one(
        stages: &[CompiledMigrationStage],
        index: usize,
        item: SessionFormatEmitted,
        output: &mut SessionFormatEmissionBuffer,
    ) -> Result<(), SessionFormatError> {
        if index == stages.len() {
            output.emit(item);
            return Ok(());
        }
        let entry = &stages[index];
        let mut emissions = SessionFormatEmissionBuffer::default();
        let result = match item {
            SessionFormatEmitted::Event(event) => entry
                .stage
                .borrow_mut()
                .transform_event(event, &mut emissions),
            SessionFormatEmitted::Run(run) => {
                entry.stage.borrow_mut().transform_run(run, &mut emissions)
            }
        };
        result.map_err(|error| {
            throw_unsupported_refusal(
                entry.migration.name(),
                entry.migration.from_version(),
                error,
                "Session",
            )
        })?;
        for emitted in emissions.values {
            Self::propagate_one(stages, index + 1, emitted, output)?;
        }
        Ok(())
    }

    /// Settle all migration stages and return the exact current inherited cut.
    pub fn finish(&mut self) -> Result<u64, SessionFormatError> {
        let mut inherited_event_count = self.source_inherited_event_count;
        for index in 0..self.stages.len() {
            let (before, rest) = self.stages.split_at_mut(index + 1);
            let entry = &before[index];
            let mut emissions = SessionFormatEmissionBuffer::default();
            let target_cut = entry
                .stage
                .borrow_mut()
                .finish(&mut emissions)
                .map_err(|error| {
                    throw_unsupported_refusal(
                        entry.migration.name(),
                        entry.migration.from_version(),
                        error,
                        "Session",
                    )
                })?;
            if let Some(predeclared) = entry.stage.borrow().header_inherited_event_count() {
                if predeclared != target_cut {
                    return Err(SessionFormatError::Format(format!(
                        "{} changed its predeclared inherited cut",
                        entry.migration.name()
                    )));
                }
            }
            inherited_event_count = Some(target_cut);
            for emitted in emissions.values {
                // `rest` begins at the downstream stage; recursion indexes it from zero.
                Self::propagate_one(rest, 0, emitted, &mut self.output)?;
            }
        }
        let finished = inherited_event_count.ok_or_else(|| {
            SessionFormatError::Format(
                "finished Session inherited event count must be a non-negative safe integer".into(),
            )
        })?;
        session_format_count(
            &Value::from(finished),
            "finished Session inherited event count",
        )
    }
}

impl SessionFormatMigrationContext for SessionFormatMigrationStream {
    fn emit_event(&mut self, event: SessionFormatEvent) {
        // Infallible propagation is impossible to represent in the context trait.
        // Fallible public use goes through `emit_event_result`; the trait method is
        // retained for decoder ergonomics and records transformation failures by
        // expanding no rows rather than fabricating data. Production catalog code
        // uses the fallible method exclusively.
        let _ = self.emit_event_result(event);
    }

    fn emit_run(&mut self, run: Box<dyn SessionFormatEventRun>) {
        let _ = self.emit_run_result(run);
    }
}

impl SessionFormatMigrationStream {
    pub fn emit_event_result(
        &mut self,
        event: SessionFormatEvent,
    ) -> Result<(), SessionFormatError> {
        Self::propagate_one(
            &self.stages,
            0,
            SessionFormatEmitted::Event(event),
            &mut self.output,
        )
    }

    pub fn emit_run_result(
        &mut self,
        run: Box<dyn SessionFormatEventRun>,
    ) -> Result<(), SessionFormatError> {
        Self::propagate_one(
            &self.stages,
            0,
            SessionFormatEmitted::Run(run),
            &mut self.output,
        )
    }
}

/// Pure physical JSON codec for one Session version's supported representations.
pub trait SessionFormatCodec: Send + Sync {
    fn version(&self) -> u64;
    fn decode_header(&self, value: &Value) -> Result<SessionFormatHeader, SessionFormatError>;
    fn create_decoder(
        &self,
        header_value: &Value,
        recovery: SessionFormatRecovery,
    ) -> Result<Box<dyn SessionFormatArtifactDecoder>, SessionFormatError>;
}

/// Stateful physical-row decoder used by streaming persistence restores.
pub trait SessionFormatArtifactDecoder: Send {
    fn header(&self) -> &SessionFormatHeader;
    fn header_inherited_event_count(&self) -> Option<u64>;
    fn decode_row(
        &mut self,
        row_value: Value,
        context: &mut dyn SessionFormatMigrationContext,
    ) -> Result<(), SessionFormatError>;
    fn finish(
        &mut self,
        context: &mut dyn SessionFormatMigrationContext,
    ) -> Result<u64, SessionFormatError>;
}

/// Stateless physical record encoder for the installed current format.
pub trait SessionFormatCurrentEncoder: Send + Sync {
    fn encode_header(
        &self,
        header: &SessionFormatHeader,
        inherited_event_count: u64,
    ) -> Result<SessionFormatJsonObject, SessionFormatError>;
    fn encode_event(
        &self,
        event: &SessionFormatEvent,
    ) -> Result<SessionFormatJsonObject, SessionFormatError>;
}

type RestoreArtifactFn = Arc<
    dyn Fn(SessionFormatArtifact) -> Result<SessionFormatArtifact, SessionFormatError>
        + Send
        + Sync,
>;

/// Inputs for a build-static physical codec and migration catalog.
pub struct SessionFormatCatalogOptions {
    pub current_version: u64,
    pub migrations: Vec<Arc<dyn SessionFormatMigration>>,
    pub codecs: Vec<Arc<dyn SessionFormatCodec>>,
    pub restore_current_header: RestoreCurrentHeaderFn,
    pub restore_current: RestoreArtifactFn,
    pub current_encoder: Arc<dyn SessionFormatCurrentEncoder>,
    pub restore_transformed_current: RestoreArtifactFn,
}

/// Header-only classification that never inspects event rows.
#[derive(Debug, Clone, PartialEq)]
pub enum SessionFormatHeaderReadResult {
    Current {
        stored_version: u64,
        target_version: u64,
        header: SessionFormatHeader,
    },
    MigrationRequired {
        stored_version: u64,
        target_version: u64,
        header: SessionFormatHeader,
    },
    Unsupported {
        stored_version: u64,
        target_version: u64,
        reason: String,
    },
    Malformed {
        stored_version: Option<u64>,
        target_version: u64,
        reason: String,
    },
}

impl SessionFormatHeaderReadResult {
    pub fn status(&self) -> &'static str {
        match self {
            Self::Current { .. } => "current",
            Self::MigrationRequired { .. } => "migration-required",
            Self::Unsupported { .. } => "unsupported",
            Self::Malformed { .. } => "malformed",
        }
    }
}

/// Policies applied by one physical-row restore.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionFormatRestoreValidation {
    Transformed,
    Current,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionFormatRestoreOptions {
    pub recovery: SessionFormatRecovery,
    pub validation: SessionFormatRestoreValidation,
}

/// Build-static physical dispatch and adjacent migration catalog.
pub struct SessionFormatCatalog {
    current_version: u64,
    chain: BehavioralSessionFormatChain,
    codecs: HashMap<u64, Arc<dyn SessionFormatCodec>>,
    restore_current: RestoreArtifactFn,
    restore_transformed_current: RestoreArtifactFn,
    current_encoder: Arc<dyn SessionFormatCurrentEncoder>,
}

impl SessionFormatCatalog {
    pub fn new(options: SessionFormatCatalogOptions) -> Result<Self, SessionFormatError> {
        let chain = BehavioralSessionFormatChain::new(
            options.current_version,
            options.migrations,
            options.restore_current_header,
        )?;
        let mut codecs = HashMap::new();
        for codec in options.codecs {
            let version = codec.version();
            if version > MAX_SAFE_INTEGER {
                return Err(SessionFormatError::InvalidVersion {
                    subject: "Session format codec version".into(),
                    value: version,
                });
            }
            if codecs.insert(version, codec.clone()).is_some() {
                return Err(SessionFormatError::Format(format!(
                    "Session format codec v{version} is duplicated"
                )));
            }
        }
        for version in 0..=chain.current_version() {
            if !codecs.contains_key(&version) {
                return Err(SessionFormatError::Format(format!(
                    "Session format codec v{version} is missing"
                )));
            }
        }
        if codecs.len() != chain.current_version() as usize + 1 {
            let invalid = codecs
                .keys()
                .copied()
                .find(|version| *version > chain.current_version())
                .unwrap_or_default();
            return Err(SessionFormatError::Format(format!(
                "Session format codec v{invalid} is newer than current v{}",
                chain.current_version()
            )));
        }
        Ok(Self {
            current_version: chain.current_version(),
            chain,
            codecs,
            restore_current: options.restore_current,
            restore_transformed_current: options.restore_transformed_current,
            current_encoder: options.current_encoder,
        })
    }

    pub fn current_version(&self) -> u64 {
        self.current_version
    }

    /// Classify and translate one header without reading event rows.
    pub fn read_header(&self, header_value: &Value) -> SessionFormatHeaderReadResult {
        let stored_version = match inspect_session_format_version(header_value) {
            Ok(version) => version,
            Err(error) => {
                return SessionFormatHeaderReadResult::Malformed {
                    stored_version: None,
                    target_version: self.current_version,
                    reason: error.to_string(),
                };
            }
        };
        if stored_version > self.current_version {
            return SessionFormatHeaderReadResult::Unsupported {
                stored_version,
                target_version: self.current_version,
                reason: format!(
                    "stored Session uses newer format v{stored_version}; this build writes v{}",
                    self.current_version
                ),
            };
        }
        let Some(codec) = self.codecs.get(&stored_version) else {
            return SessionFormatHeaderReadResult::Unsupported {
                stored_version,
                target_version: self.current_version,
                reason: format!("this build has no Session format codec for v{stored_version}"),
            };
        };
        let decoded = match codec.decode_header(header_value) {
            Ok(header) => header,
            Err(error) => {
                return SessionFormatHeaderReadResult::Malformed {
                    stored_version: Some(stored_version),
                    target_version: self.current_version,
                    reason: error.to_string(),
                };
            }
        };
        let decoded = match snapshot_session_format_header(
            &decoded,
            &format!("format v{stored_version} header"),
        ) {
            Ok(header) => header,
            Err(error) => {
                return SessionFormatHeaderReadResult::Malformed {
                    stored_version: Some(stored_version),
                    target_version: self.current_version,
                    reason: error.to_string(),
                };
            }
        };
        match self.chain.migrate_header(&decoded) {
            Ok(header) if stored_version == self.current_version => {
                SessionFormatHeaderReadResult::Current {
                    stored_version,
                    target_version: self.current_version,
                    header,
                }
            }
            Ok(header) => SessionFormatHeaderReadResult::MigrationRequired {
                stored_version,
                target_version: self.current_version,
                header,
            },
            Err(error @ SessionFormatError::UnsupportedMigration(_)) => {
                SessionFormatHeaderReadResult::Unsupported {
                    stored_version,
                    target_version: self.current_version,
                    reason: error.to_string(),
                }
            }
            Err(error) => SessionFormatHeaderReadResult::Malformed {
                stored_version: Some(stored_version),
                target_version: self.current_version,
                reason: error.to_string(),
            },
        }
    }

    fn artifact_codec(
        &self,
        header_value: &Value,
    ) -> Result<(u64, Arc<dyn SessionFormatCodec>), SessionFormatError> {
        let stored_version = inspect_session_format_version(header_value)?;
        if stored_version > self.current_version {
            return Err(unsupported_migration(format!(
                "stored Session uses newer format v{stored_version}; this build writes v{}",
                self.current_version
            )));
        }
        let Some(codec) = self.codecs.get(&stored_version) else {
            return Err(unsupported_migration(format!(
                "this build has no Session format codec for v{stored_version}"
            )));
        };
        Ok((stored_version, codec.clone()))
    }

    /// Encode one current physical header record.
    pub fn encode_current_header(
        &self,
        header: &SessionFormatHeader,
        inherited_event_count: u64,
    ) -> Result<SessionFormatJsonObject, SessionFormatError> {
        if inspect_session_format_version(&Value::Object(header.clone()))? != self.current_version {
            return Err(SessionFormatError::Format(format!(
                "encodeCurrent requires Session format v{}",
                self.current_version
            )));
        }
        let encoded = self
            .current_encoder
            .encode_header(header, inherited_event_count)?;
        if inspect_session_format_version(&Value::Object(encoded.clone()))? != self.current_version
        {
            return Err(SessionFormatError::Format(
                "current Session codec returned a non-current header".into(),
            ));
        }
        Ok(encoded)
    }

    /// Encode one current physical event record.
    pub fn encode_current_event(
        &self,
        event: &SessionFormatEvent,
    ) -> Result<SessionFormatJsonObject, SessionFormatError> {
        self.current_encoder.encode_event(event)
    }

    /// Create one single-pass physical-row restore into current logical events.
    pub fn create_restore(
        &self,
        header_value: &Value,
        options: SessionFormatRestoreOptions,
    ) -> Result<Box<dyn SessionFormatRestore>, SessionFormatError> {
        let (stored_version, codec) = self.artifact_codec(header_value)?;
        let decoder = codec.create_decoder(header_value, options.recovery)?;
        if stored_version == self.current_version {
            Ok(Box::new(CurrentSessionFormatRestore {
                header: decoder.header().clone(),
                decoder,
                collector: SessionFormatEventCollector::default(),
                restore_artifact: if options.validation == SessionFormatRestoreValidation::Current {
                    self.restore_current.clone()
                } else {
                    Arc::new(Ok)
                },
                current_version: self.current_version,
            }))
        } else {
            let migration = self
                .chain
                .create_stream(decoder.header(), decoder.header_inherited_event_count())?;
            Ok(Box::new(MigratingSessionFormatRestore {
                header: migration.header().clone(),
                decoder,
                migration,
                restore_artifact: if options.validation == SessionFormatRestoreValidation::Current {
                    self.restore_current.clone()
                } else {
                    self.restore_transformed_current.clone()
                },
                validation: options.validation,
                source_version: stored_version,
                current_version: self.current_version,
            }))
        }
    }
}

fn finish_decoder(
    decoder: &mut dyn SessionFormatArtifactDecoder,
    context: &mut dyn SessionFormatMigrationContext,
    source_inherited_event_count: Option<u64>,
) -> Result<u64, SessionFormatError> {
    let inherited_event_count = decoder.finish(context)?;
    if source_inherited_event_count.is_some_and(|predeclared| predeclared != inherited_event_count)
    {
        return Err(SessionFormatError::Format(
            "streaming decoder changed its predeclared inherited cut".into(),
        ));
    }
    Ok(inherited_event_count)
}

fn restore_current_version(
    artifact: SessionFormatArtifact,
    current_version: u64,
) -> Result<SessionFormatArtifact, SessionFormatError> {
    let version = inspect_session_format_version(&Value::Object(artifact.header.clone()))?;
    if version != current_version {
        return Err(SessionFormatError::Format(format!(
            "current Session restorer returned v{version}; expected v{current_version}"
        )));
    }
    Ok(artifact)
}

fn expand_emitted(items: Vec<SessionFormatEmitted>) -> Vec<SessionFormatEvent> {
    let mut events = Vec::new();
    for item in items {
        match item {
            SessionFormatEmitted::Event(event) => events.push(event),
            SessionFormatEmitted::Run(run) => events.extend(run.expand()),
        }
    }
    events
}

/// One caller-owned physical-row restore whose final value is a current logical artifact.
pub trait SessionFormatRestore: Send {
    fn header(&self) -> &SessionFormatHeader;
    fn decode_row(&mut self, row_value: Value) -> Result<(), SessionFormatError>;
    fn finish(&mut self) -> Result<SessionFormatArtifact, SessionFormatError>;
}

struct CurrentSessionFormatRestore {
    header: SessionFormatHeader,
    decoder: Box<dyn SessionFormatArtifactDecoder>,
    collector: SessionFormatEventCollector,
    restore_artifact: RestoreArtifactFn,
    current_version: u64,
}

impl SessionFormatRestore for CurrentSessionFormatRestore {
    fn header(&self) -> &SessionFormatHeader {
        &self.header
    }

    fn decode_row(&mut self, row_value: Value) -> Result<(), SessionFormatError> {
        self.decoder.decode_row(row_value, &mut self.collector)
    }

    fn finish(&mut self) -> Result<SessionFormatArtifact, SessionFormatError> {
        let source_cut = self.decoder.header_inherited_event_count();
        let inherited_event_count =
            finish_decoder(self.decoder.as_mut(), &mut self.collector, source_cut)?;
        let artifact = SessionFormatArtifact {
            header: self.header.clone(),
            inherited_event_count,
            events: std::mem::take(&mut self.collector.values),
        };
        restore_current_version((self.restore_artifact)(artifact)?, self.current_version)
    }
}

struct MigratingSessionFormatRestore {
    header: SessionFormatHeader,
    decoder: Box<dyn SessionFormatArtifactDecoder>,
    migration: SessionFormatMigrationStream,
    restore_artifact: RestoreArtifactFn,
    validation: SessionFormatRestoreValidation,
    source_version: u64,
    current_version: u64,
}

impl MigratingSessionFormatRestore {
    fn decode_decoder_row(&mut self, row_value: Value) -> Result<(), SessionFormatError> {
        // Decode rows into a temporary buffer, then feed them through the fallible
        // stream API. This preserves row order exactly while avoiding type-erased
        // lifetime coupling between the decoder and the pipeline.
        let mut buffer = SessionFormatEmissionBuffer::default();
        self.decoder.decode_row(row_value, &mut buffer)?;
        for item in buffer.values {
            match item {
                SessionFormatEmitted::Event(event) => self.migration.emit_event_result(event)?,
                SessionFormatEmitted::Run(run) => self.migration.emit_run_result(run)?,
            }
        }
        Ok(())
    }
}

impl SessionFormatRestore for MigratingSessionFormatRestore {
    fn header(&self) -> &SessionFormatHeader {
        &self.header
    }

    fn decode_row(&mut self, row_value: Value) -> Result<(), SessionFormatError> {
        self.decode_decoder_row(row_value)
    }

    fn finish(&mut self) -> Result<SessionFormatArtifact, SessionFormatError> {
        let mut buffer = SessionFormatEmissionBuffer::default();
        let source_cut = self.decoder.header_inherited_event_count();
        let decoder_cut = finish_decoder(self.decoder.as_mut(), &mut buffer, source_cut)?;
        debug_assert_eq!(Some(decoder_cut), source_cut.or(Some(decoder_cut)));
        for item in buffer.values {
            match item {
                SessionFormatEmitted::Event(event) => self.migration.emit_event_result(event)?,
                SessionFormatEmitted::Run(run) => self.migration.emit_run_result(run)?,
            }
        }
        let inherited_event_count = self.migration.finish()?;
        let artifact = SessionFormatArtifact {
            header: self.header.clone(),
            inherited_event_count,
            events: expand_emitted(self.migration.take_output()),
        };
        let restored = match (self.restore_artifact)(artifact) {
            Ok(artifact) => artifact,
            Err(error) => {
                if self.validation == SessionFormatRestoreValidation::Current
                    || matches!(error, SessionFormatError::UnsupportedMigration(_))
                {
                    return Err(error);
                }
                return Err(unsupported_migration(format!(
                    "Session migration from v{} to v{} refuses the transformed artifact: {}",
                    self.source_version, self.current_version, error
                )));
            }
        };
        restore_current_version(restored, self.current_version)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    fn header(version: u64) -> SessionFormatHeader {
        let mut object = SessionFormatHeader::new();
        object.insert("version".into(), json!(version));
        object.insert("id".into(), json!("s"));
        object.insert("createdAt".into(), json!(1));
        object.insert("isSeeded".into(), json!(false));
        object.insert("delegationDepth".into(), json!(0));
        object
    }

    #[test]
    fn validates_counts_versions_and_headers() {
        assert_eq!(session_format_count(&json!(0), "n").unwrap(), 0);
        assert_eq!(
            session_format_count(&json!(MAX_SAFE_INTEGER), "n").unwrap(),
            MAX_SAFE_INTEGER
        );
        assert!(session_format_count(&json!(-1), "n").is_err());
        assert!(session_format_count(&json!(1.5), "n").is_err());
        assert!(snapshot_session_format_header(&header(4), "Session header").is_ok());
        let mut bad = header(4);
        bad.insert("id".into(), json!(1));
        assert!(snapshot_session_format_header(&bad, "Session header").is_err());
    }

    struct AddOneMigration;

    struct AddOneStage {
        target_cut: u64,
    }

    impl SessionFormatMigrationStage for AddOneStage {
        fn header_inherited_event_count(&self) -> Option<u64> {
            Some(self.target_cut)
        }

        fn transform_event(
            &mut self,
            mut event: SessionFormatEvent,
            context: &mut dyn SessionFormatMigrationContext,
        ) -> Result<(), SessionFormatError> {
            event.insert("migrated".into(), json!(true));
            context.emit_event(event);
            Ok(())
        }

        fn finish(
            &mut self,
            _context: &mut dyn SessionFormatMigrationContext,
        ) -> Result<u64, SessionFormatError> {
            Ok(self.target_cut)
        }
    }

    impl SessionFormatMigration for AddOneMigration {
        fn name(&self) -> &str {
            "test-v0-to-v1"
        }
        fn from_version(&self) -> u64 {
            0
        }
        fn to_version(&self) -> u64 {
            1
        }
        fn migrate_header(
            &self,
            header: &SessionFormatHeader,
        ) -> Result<SessionFormatHeader, SessionFormatError> {
            let mut target = header.clone();
            target.insert("version".into(), json!(1));
            Ok(target)
        }
        fn create_stage(
            &self,
            input: SessionFormatMigrationStageInput,
        ) -> Result<Box<dyn SessionFormatMigrationStage>, SessionFormatError> {
            Ok(Box::new(AddOneStage {
                target_cut: input.source_inherited_event_count.unwrap_or(0),
            }))
        }
        fn validate_target_header(
            &self,
            _header: &SessionFormatHeader,
        ) -> Result<(), SessionFormatError> {
            Ok(())
        }
    }

    #[test]
    fn chains_headers_events_and_inherited_cut() {
        let chain =
            BehavioralSessionFormatChain::new(1, vec![Arc::new(AddOneMigration)], Arc::new(Ok))
                .unwrap();
        let migrated = chain.migrate_header(&header(0)).unwrap();
        assert_eq!(migrated.get("version"), Some(&json!(1)));
        let mut stream = chain.create_stream(&header(0), Some(2)).unwrap();
        let mut event = SessionFormatEvent::new();
        event.insert("type".into(), json!("x"));
        stream.emit_event_result(event).unwrap();
        assert_eq!(stream.finish().unwrap(), 2);
        let out = stream.take_output();
        assert_eq!(out.len(), 1);
        let events = expand_emitted(out);
        assert_eq!(events[0].get("migrated"), Some(&json!(true)));
    }
}
