//! Physical codec dispatch, adjacent migration-chain compilation, and single-pass restore.
//!
//! This is the Rust counterpart of `packages/session/session-format/src/catalog.ts`,
//! `chain.ts`, `context.ts`, `json.ts`, and `types.ts` narrowed to the behavior the
//! first-party catalog composes. Codec and migration implementations are supplied by
//! their owning migration crates behind the object-safe traits declared here.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use dsh_core::ids::MAX_SAFE_INTEGER;
use dsh_prelude::serde_json::Value;
use dsh_session_session_format::SessionFormatError;

pub type SessionFormatJsonValue = Value;
pub type SessionFormatHeader = Value;
pub type SessionFormatEvent = Value;

pub type FormatResult<T> = Result<T, SessionFormatError>;
pub type SessionFormatArtifactRestorer =
    Arc<dyn Fn(SessionFormatArtifact) -> FormatResult<SessionFormatArtifact> + Send + Sync>;
pub type SessionFormatHeaderRestorer =
    Arc<dyn Fn(SessionFormatHeader) -> FormatResult<SessionFormatHeader> + Send + Sync>;

/// One detached complete logical Session artifact.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionFormatArtifact {
    pub header: SessionFormatHeader,
    /// Exact inherited prefix length, available only after a body read.
    pub inherited_event_count: u64,
    pub events: Vec<SessionFormatEvent>,
}

/// Physical-row failure policy selected once for one restore.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SessionFormatRecovery {
    Strict,
    Recoverable,
}

/// Artifact-validation policy applied by one physical-row restore.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SessionFormatValidation {
    Transformed,
    Current,
}

/// Policies applied by one physical-row restore.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SessionFormatRestoreOptions {
    pub recovery: SessionFormatRecovery,
    pub validation: SessionFormatValidation,
}

fn format_error(message: impl Into<String>) -> SessionFormatError {
    SessionFormatError::Format(message.into())
}

fn unsupported(message: impl Into<String>) -> SessionFormatError {
    SessionFormatError::UnsupportedMigration(message.into())
}

fn is_object(value: &Value) -> bool {
    value.as_object().is_some()
}

fn json_count(value: Option<&Value>, label: &str) -> FormatResult<u64> {
    let count = value
        .and_then(Value::as_u64)
        .filter(|count| *count <= MAX_SAFE_INTEGER)
        .ok_or_else(|| format_error(format!("{label} must be a non-negative safe integer")))?;
    Ok(count)
}

/// Read only the version required for directional dispatch.
pub fn inspect_session_format_version(header_value: &Value) -> FormatResult<u64> {
    if !is_object(header_value) {
        return Err(format_error("Session header must be a JSON object"));
    }
    json_count(header_value.get("version"), "Session format version")
}

/// Validate the logical metadata envelope without inspecting an event body.
pub fn snapshot_session_format_header(
    header: &Value,
    label: &str,
) -> FormatResult<SessionFormatHeader> {
    if !is_object(header) {
        return Err(format_error(format!("{label} must be a JSON object")));
    }
    inspect_session_format_version(header)?;
    if header.get("id").and_then(Value::as_str).is_none() {
        return Err(format_error(format!("{label} id must be a string")));
    }
    json_count(header.get("createdAt"), &format!("{label} createdAt"))?;
    if header.get("isSeeded").and_then(Value::as_bool).is_none() {
        return Err(format_error(format!("{label} isSeeded must be a boolean")));
    }
    json_count(
        header.get("delegationDepth"),
        &format!("{label} delegationDepth"),
    )?;
    Ok(header.clone())
}

/// Events retained in source order by the terminal migration output.
#[derive(Debug, Default)]
pub struct SessionFormatEventCollector {
    values: Vec<SessionFormatEvent>,
}

impl SessionFormatEventCollector {
    pub fn values(&self) -> &[SessionFormatEvent] {
        &self.values
    }

    pub fn into_values(self) -> Vec<SessionFormatEvent> {
        self.values
    }
}

/// A codec-owned compact run that adjacent migrations may consume without expanding.
pub trait SessionFormatEventRun: Send {
    fn run_type(&self) -> &str;
    fn first_seq(&self) -> u64;
    fn event_count(&self) -> u64;
    /// Expand the run for a migration that has no direct handler.
    fn expand(&self) -> Vec<SessionFormatEvent>;
}

impl std::fmt::Debug for dyn SessionFormatEventRun {
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        output
            .debug_struct("SessionFormatEventRun")
            .field("run_type", &self.run_type())
            .field("first_seq", &self.first_seq())
            .field("event_count", &self.event_count())
            .finish()
    }
}

/// Synchronous output channel owned by a compiled migration stream.
pub trait SessionFormatMigrationContext {
    fn emit_event(&mut self, event: SessionFormatEvent) -> FormatResult<()>;
    fn emit_run(&mut self, run: Box<dyn SessionFormatEventRun>) -> FormatResult<()>;
}

impl SessionFormatMigrationContext for SessionFormatEventCollector {
    fn emit_event(&mut self, event: SessionFormatEvent) -> FormatResult<()> {
        self.values.push(event);
        Ok(())
    }

    fn emit_run(&mut self, run: Box<dyn SessionFormatEventRun>) -> FormatResult<()> {
        for event in run.expand() {
            self.values.push(event);
        }
        Ok(())
    }
}

/// Stateful physical-row decoder used by streaming persistence restores.
pub trait SessionFormatArtifactDecoder {
    fn header(&self) -> &SessionFormatHeader;
    /// Inherited cut known before body decoding; current formats may derive it at EOF.
    fn header_inherited_event_count(&self) -> Option<u64>;
    fn decode_row(
        &mut self,
        row_value: SessionFormatJsonValue,
        context: &mut dyn SessionFormatMigrationContext,
    ) -> FormatResult<()>;
    /// Finish row validation and return the exact inherited cut.
    fn finish(&mut self, context: &mut dyn SessionFormatMigrationContext) -> FormatResult<u64>;
}

/// Pure physical JSON codec for one Session version's supported representations.
pub trait SessionFormatCodec: Send + Sync {
    fn version(&self) -> u64;
    fn decode_header(&self, value: &SessionFormatJsonValue) -> FormatResult<SessionFormatHeader>;
    fn create_decoder(
        &self,
        header_value: &SessionFormatJsonValue,
        recovery: SessionFormatRecovery,
    ) -> FormatResult<Box<dyn SessionFormatArtifactDecoder>>;
}

/// Stateless physical record encoder for the installed current format.
pub trait SessionFormatCurrentEncoder: Send + Sync {
    fn encode_header(
        &self,
        header: &SessionFormatHeader,
        inherited_event_count: u64,
    ) -> FormatResult<SessionFormatJsonValue>;
    fn encode_event(&self, event: &SessionFormatEvent) -> FormatResult<SessionFormatJsonValue>;
}

/// Inputs supplied when one adjacent body stage is created.
pub struct SessionFormatMigrationStageInput {
    pub source_header: SessionFormatHeader,
    pub target_header: SessionFormatHeader,
    pub source_inherited_event_count: Option<u64>,
    pub source_kind: SessionFormatMigrationSourceKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionFormatMigrationSourceKind {
    Decoded,
    Transformed,
}

/// Stateful adjacent migration stage used by streaming persistence restores.
pub trait SessionFormatMigrationStage {
    /// Target inherited cut when it is unchanged and known before EOF.
    fn header_inherited_event_count(&self) -> Option<u64>;
    fn transform_event(
        &mut self,
        event: SessionFormatEvent,
        context: &mut dyn SessionFormatMigrationContext,
    ) -> FormatResult<()>;
    fn transform_run(
        &mut self,
        run: Box<dyn SessionFormatEventRun>,
        context: &mut dyn SessionFormatMigrationContext,
    ) -> FormatResult<()>;
    /// Emit trailing target items and return the exact target inherited cut.
    fn finish(&mut self, context: &mut dyn SessionFormatMigrationContext) -> FormatResult<u64>;
}

/// One independently maintained adjacent streaming migration.
pub trait SessionFormatMigration: Send + Sync {
    fn name(&self) -> &str;
    fn from_version(&self) -> u64;
    fn to_version(&self) -> u64;
    fn migrate_header(&self, header: &SessionFormatHeader) -> FormatResult<SessionFormatHeader>;
    fn create_stage(
        &self,
        input: SessionFormatMigrationStageInput,
    ) -> FormatResult<Box<dyn SessionFormatMigrationStage>>;
    /// Refuse any header that the adjacent target writer cannot emit.
    fn validate_target_header(&self, header: &SessionFormatHeader) -> FormatResult<()>;
}

fn validate_migration(migration: &Arc<dyn SessionFormatMigration>) -> FormatResult<()> {
    let name = migration.name();
    if name.is_empty() {
        return Err(format_error(
            "Session migration name must be a non-empty string",
        ));
    }
    let from = migration.from_version();
    let to = migration.to_version();
    if from > MAX_SAFE_INTEGER {
        return Err(format_error(format!(
            "{name} fromVersion must be a non-negative safe integer"
        )));
    }
    if to > MAX_SAFE_INTEGER {
        return Err(format_error(format!(
            "{name} toVersion must be a non-negative safe integer"
        )));
    }
    if to != from + 1 {
        return Err(format_error(format!(
            "{name} must declare adjacent v{from}->v{}",
            from + 1
        )));
    }
    Ok(())
}

fn refusal(
    migration_name: &str,
    from_version: u64,
    error: SessionFormatError,
    subject: &str,
) -> SessionFormatError {
    if matches!(error, SessionFormatError::UnsupportedMigration(_)) {
        return error;
    }
    unsupported(format!(
        "{migration_name} refuses this format v{from_version} {subject}: {error}"
    ))
}

/// Inputs that compile a build-static physical codec and migration catalog.
pub struct SessionFormatCatalogOptions {
    pub current_version: u64,
    pub codecs: Vec<Arc<dyn SessionFormatCodec>>,
    pub current_encoder: Arc<dyn SessionFormatCurrentEncoder>,
    pub migrations: Vec<Arc<dyn SessionFormatMigration>>,
    pub restore_current: SessionFormatArtifactRestorer,
    pub restore_transformed_current: SessionFormatArtifactRestorer,
    pub restore_current_header: SessionFormatHeaderRestorer,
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

/// Compiled physical dispatch and complete adjacent chain.
pub struct SessionFormatCatalog {
    current_version: u64,
    codecs: HashMap<u64, Arc<dyn SessionFormatCodec>>,
    current_encoder: Arc<dyn SessionFormatCurrentEncoder>,
    migrations: Vec<Arc<dyn SessionFormatMigration>>,
    restore_current: SessionFormatArtifactRestorer,
    restore_transformed_current: SessionFormatArtifactRestorer,
    restore_current_header: SessionFormatHeaderRestorer,
}

impl SessionFormatCatalog {
    pub fn current_version(&self) -> u64 {
        self.current_version
    }

    fn migration_plan(
        &self,
        from_version: u64,
    ) -> FormatResult<&[Arc<dyn SessionFormatMigration>]> {
        if from_version > MAX_SAFE_INTEGER {
            return Err(format_error(
                "stored Session format version must be a non-negative safe integer",
            ));
        }
        if from_version > self.current_version {
            return Err(unsupported(format!(
                "stored Session uses newer format v{from_version}; this build writes v{}",
                self.current_version
            )));
        }
        Ok(&self.migrations[from_version as usize..])
    }

    fn advance_header(
        migration: &Arc<dyn SessionFormatMigration>,
        source: &SessionFormatHeader,
    ) -> FormatResult<SessionFormatHeader> {
        let input =
            snapshot_session_format_header(source, &format!("{} header input", migration.name()))?;
        let target = migration.migrate_header(&input).map_err(|error| {
            refusal(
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
        if inspect_session_format_version(&current)? != migration.to_version() {
            return Err(format_error(format!(
                "{} header returned v{}; expected v{}",
                migration.name(),
                inspect_session_format_version(&current)?,
                migration.to_version()
            )));
        }
        migration
            .validate_target_header(&current)
            .map_err(|error| {
                refusal(
                    migration.name(),
                    migration.from_version(),
                    error,
                    "Session header",
                )
            })?;
        Ok(current)
    }

    fn migrate_header(&self, source: &SessionFormatHeader) -> FormatResult<SessionFormatHeader> {
        let mut current = snapshot_session_format_header(source, "stored Session header")?;
        let plan = self.migration_plan(inspect_session_format_version(&current)?)?;
        for migration in plan {
            current = Self::advance_header(migration, &current)?;
        }
        current = snapshot_session_format_header(
            &(self.restore_current_header)(current)?,
            "current Session header restoration",
        )?;
        let version = inspect_session_format_version(&current)?;
        if version != self.current_version {
            return Err(format_error(format!(
                "current Session header restorer returned v{version}; expected v{}",
                self.current_version
            )));
        }
        Ok(current)
    }

    /// Classify and translate one header without reading event rows.
    pub fn read_header(
        &self,
        header_value: &SessionFormatJsonValue,
    ) -> SessionFormatHeaderReadResult {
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
        let decoded = codec.decode_header(header_value).and_then(|header| {
            snapshot_session_format_header(&header, &format!("format v{stored_version} header"))
        });
        let result = decoded.and_then(|header| self.migrate_header(&header));
        match result {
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
        header_value: &SessionFormatJsonValue,
    ) -> FormatResult<(u64, Arc<dyn SessionFormatCodec>)> {
        let stored_version = inspect_session_format_version(header_value)?;
        if stored_version > self.current_version {
            return Err(unsupported(format!(
                "stored Session uses newer format v{stored_version}; this build writes v{}",
                self.current_version
            )));
        }
        let codec = self.codecs.get(&stored_version).cloned().ok_or_else(|| {
            unsupported(format!(
                "this build has no Session format codec for v{stored_version}"
            ))
        })?;
        Ok((stored_version, codec))
    }

    /// Encode one current physical header record.
    pub fn encode_current_header(
        &self,
        header: &SessionFormatHeader,
        inherited_event_count: u64,
    ) -> FormatResult<SessionFormatJsonValue> {
        if inspect_session_format_version(header)? != self.current_version {
            return Err(format_error(format!(
                "encodeCurrent requires Session format v{}",
                self.current_version
            )));
        }
        json_count(
            Some(&Value::from(inherited_event_count)),
            "Session inherited event count",
        )?;
        let encoded = self
            .current_encoder
            .encode_header(header, inherited_event_count)?;
        if inspect_session_format_version(&encoded)? != self.current_version {
            return Err(format_error(
                "current Session codec returned a non-current header",
            ));
        }
        Ok(encoded)
    }

    /// Encode one current physical event record.
    pub fn encode_current_event(
        &self,
        event: &SessionFormatEvent,
    ) -> FormatResult<SessionFormatJsonValue> {
        self.current_encoder.encode_event(event)
    }

    /// Create one single-pass physical-row restore into current logical events.
    pub fn create_restore(
        &self,
        header_value: &SessionFormatJsonValue,
        restore_options: SessionFormatRestoreOptions,
    ) -> FormatResult<Box<dyn SessionFormatRestore>> {
        let (stored_version, codec) = self.artifact_codec(header_value)?;
        let decoder = codec.create_decoder(header_value, restore_options.recovery)?;
        let source_cut = decoder.header_inherited_event_count();
        if stored_version == self.current_version {
            let restorer = if restore_options.validation == SessionFormatValidation::Current {
                self.restore_current.clone()
            } else {
                Arc::new(|artifact| Ok(artifact)) as SessionFormatArtifactRestorer
            };
            return Ok(Box::new(CurrentSessionFormatRestore::new(
                decoder,
                source_cut,
                restorer,
                self.current_version,
            )));
        }
        let migration = self.create_stream(decoder.header().clone(), source_cut)?;
        Ok(Box::new(MigratingSessionFormatRestore::new(
            decoder,
            source_cut,
            migration,
            if restore_options.validation == SessionFormatValidation::Current {
                self.restore_current.clone()
            } else {
                self.restore_transformed_current.clone()
            },
            restore_options.validation,
            stored_version,
            self.current_version,
        )))
    }

    fn create_stream(
        &self,
        source_header: SessionFormatHeader,
        source_cut: Option<u64>,
    ) -> FormatResult<SessionFormatMigrationStream> {
        if let Some(cut) = source_cut {
            json_count(Some(&Value::from(cut)), "Session inherited event count")?;
        }
        let mut header = source_header;
        let mut inherited_event_count = source_cut;
        let plan = self
            .migration_plan(inspect_session_format_version(&header)?)?
            .to_vec();
        let mut stages = Vec::with_capacity(plan.len());
        for (index, migration) in plan.iter().enumerate() {
            let target_header = Self::advance_header(migration, &header)?;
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
                    refusal(migration.name(), migration.from_version(), error, "Session")
                })?;
            inherited_event_count = stage.header_inherited_event_count();
            header = target_header;
            stages.push(OrderedMigrationStage {
                migration: migration.clone(),
                stage,
            });
        }
        Ok(SessionFormatMigrationStream {
            header,
            source_inherited_event_count: source_cut,
            stages,
            output: SessionFormatEventCollector::default(),
        })
    }
}

struct OrderedMigrationStage {
    migration: Arc<dyn SessionFormatMigration>,
    stage: Box<dyn SessionFormatMigrationStage>,
}

struct PipelineContext<'a> {
    stages: &'a mut [OrderedMigrationStage],
    output: &'a mut SessionFormatEventCollector,
}

impl SessionFormatMigrationContext for PipelineContext<'_> {
    fn emit_event(&mut self, event: SessionFormatEvent) -> FormatResult<()> {
        propagate_event(self.stages, self.output, event)
    }

    fn emit_run(&mut self, run: Box<dyn SessionFormatEventRun>) -> FormatResult<()> {
        propagate_run(self.stages, self.output, run)
    }
}

fn propagate_event(
    stages: &mut [OrderedMigrationStage],
    output: &mut SessionFormatEventCollector,
    event: SessionFormatEvent,
) -> FormatResult<()> {
    if stages.is_empty() {
        return output.emit_event(event);
    }
    let (first, rest) = stages.split_at_mut(1);
    let entry = &mut first[0];
    let mut downstream = PipelineContext {
        stages: rest,
        output,
    };
    entry
        .stage
        .transform_event(event, &mut downstream)
        .map_err(|error| {
            refusal(
                entry.migration.name(),
                entry.migration.from_version(),
                error,
                "Session",
            )
        })
}

fn propagate_run(
    stages: &mut [OrderedMigrationStage],
    output: &mut SessionFormatEventCollector,
    run: Box<dyn SessionFormatEventRun>,
) -> FormatResult<()> {
    if stages.is_empty() {
        return output.emit_run(run);
    }
    let (first, rest) = stages.split_at_mut(1);
    let entry = &mut first[0];
    let mut downstream = PipelineContext {
        stages: rest,
        output,
    };
    entry
        .stage
        .transform_run(run, &mut downstream)
        .map_err(|error| {
            refusal(
                entry.migration.name(),
                entry.migration.from_version(),
                error,
                "Session",
            )
        })
}

fn finish_stages(
    stages: &mut [OrderedMigrationStage],
    output: &mut SessionFormatEventCollector,
) -> FormatResult<u64> {
    if stages.is_empty() {
        return Err(format_error(
            "finished Session inherited event count must be a non-negative safe integer",
        ));
    }
    let (first, rest) = stages.split_at_mut(1);
    let entry = &mut first[0];
    let own_cut = {
        let mut downstream = PipelineContext {
            stages: rest,
            output,
        };
        entry.stage.finish(&mut downstream).map_err(|error| {
            refusal(
                entry.migration.name(),
                entry.migration.from_version(),
                error,
                "Session",
            )
        })?
    };
    if let Some(predeclared) = entry.stage.header_inherited_event_count()
        && predeclared != own_cut
    {
        return Err(format_error(format!(
            "{} changed its predeclared inherited cut",
            entry.migration.name()
        )));
    }
    if rest.is_empty() {
        json_count(
            Some(&Value::from(own_cut)),
            "finished Session inherited event count",
        )
    } else {
        finish_stages(rest, output)
    }
}

/// One composed migration chain that emits settled current events to its owner.
pub struct SessionFormatMigrationStream {
    header: SessionFormatHeader,
    source_inherited_event_count: Option<u64>,
    stages: Vec<OrderedMigrationStage>,
    output: SessionFormatEventCollector,
}

impl SessionFormatMigrationStream {
    pub fn header(&self) -> &SessionFormatHeader {
        &self.header
    }

    pub fn collected_events(&self) -> &[SessionFormatEvent] {
        self.output.values()
    }

    pub fn into_collected_events(self) -> Vec<SessionFormatEvent> {
        self.output.into_values()
    }

    /// Settle all migration stages and return the exact current inherited cut.
    pub fn finish(&mut self) -> FormatResult<u64> {
        if self.stages.is_empty() {
            let inherited = self.source_inherited_event_count.ok_or_else(|| {
                format_error(
                    "finished Session inherited event count must be a non-negative safe integer",
                )
            })?;
            return json_count(
                Some(&Value::from(inherited)),
                "finished Session inherited event count",
            );
        }
        finish_stages(&mut self.stages, &mut self.output)
    }
}

impl SessionFormatMigrationContext for SessionFormatMigrationStream {
    fn emit_event(&mut self, event: SessionFormatEvent) -> FormatResult<()> {
        propagate_event(&mut self.stages, &mut self.output, event)
    }

    fn emit_run(&mut self, run: Box<dyn SessionFormatEventRun>) -> FormatResult<()> {
        propagate_run(&mut self.stages, &mut self.output, run)
    }
}

/// One caller-owned physical-row restore whose final value is a current logical artifact.
pub trait SessionFormatRestore {
    /// Current logical header available before body decoding.
    fn header(&self) -> &SessionFormatHeader;
    fn decode_row(&mut self, row_value: SessionFormatJsonValue) -> FormatResult<()>;
    fn finish(&mut self) -> FormatResult<SessionFormatArtifact>;
}

struct CurrentSessionFormatRestore {
    decoder: Option<Box<dyn SessionFormatArtifactDecoder>>,
    source_inherited_event_count: Option<u64>,
    restore_artifact: SessionFormatArtifactRestorer,
    current_version: u64,
    header: SessionFormatHeader,
    collector: SessionFormatEventCollector,
}

impl CurrentSessionFormatRestore {
    fn new(
        decoder: Box<dyn SessionFormatArtifactDecoder>,
        source_inherited_event_count: Option<u64>,
        restore_artifact: SessionFormatArtifactRestorer,
        current_version: u64,
    ) -> Self {
        let header = decoder.header().clone();
        Self {
            decoder: Some(decoder),
            source_inherited_event_count,
            restore_artifact,
            current_version,
            header,
            collector: SessionFormatEventCollector::default(),
        }
    }
}

impl SessionFormatRestore for CurrentSessionFormatRestore {
    fn header(&self) -> &SessionFormatHeader {
        &self.header
    }

    fn decode_row(&mut self, row_value: SessionFormatJsonValue) -> FormatResult<()> {
        let mut decoder = self
            .decoder
            .take()
            .ok_or_else(|| format_error("Session restore decoder is unavailable"))?;
        let result = decoder.decode_row(row_value, &mut self.collector);
        self.decoder = Some(decoder);
        result
    }

    fn finish(&mut self) -> FormatResult<SessionFormatArtifact> {
        let mut decoder = self
            .decoder
            .take()
            .ok_or_else(|| format_error("Session restore decoder is unavailable"))?;
        let inherited = decoder.finish(&mut self.collector)?;
        if let Some(predeclared) = self.source_inherited_event_count
            && predeclared != inherited
        {
            return Err(format_error(
                "streaming decoder changed its predeclared inherited cut",
            ));
        }
        self.decoder = Some(decoder);
        let artifact = (self.restore_artifact)(SessionFormatArtifact {
            header: self.header.clone(),
            inherited_event_count: inherited,
            events: std::mem::take(&mut self.collector.values),
        })?;
        restore_current_version(artifact, self.current_version)
    }
}

struct MigratingSessionFormatRestore {
    decoder: Option<Box<dyn SessionFormatArtifactDecoder>>,
    source_inherited_event_count: Option<u64>,
    migration: SessionFormatMigrationStream,
    restore_artifact: SessionFormatArtifactRestorer,
    validation: SessionFormatValidation,
    source_version: u64,
    current_version: u64,
    header: SessionFormatHeader,
}

impl MigratingSessionFormatRestore {
    #[allow(clippy::too_many_arguments)]
    fn new(
        decoder: Box<dyn SessionFormatArtifactDecoder>,
        source_inherited_event_count: Option<u64>,
        migration: SessionFormatMigrationStream,
        restore_artifact: SessionFormatArtifactRestorer,
        validation: SessionFormatValidation,
        source_version: u64,
        current_version: u64,
    ) -> Self {
        let header = migration.header().clone();
        Self {
            decoder: Some(decoder),
            source_inherited_event_count,
            migration,
            restore_artifact,
            validation,
            source_version,
            current_version,
            header,
        }
    }
}

impl SessionFormatMigrationContext for MigratingSessionFormatRestore {
    fn emit_event(&mut self, event: SessionFormatEvent) -> FormatResult<()> {
        self.migration.emit_event(event)
    }

    fn emit_run(&mut self, run: Box<dyn SessionFormatEventRun>) -> FormatResult<()> {
        self.migration.emit_run(run)
    }
}

impl SessionFormatRestore for MigratingSessionFormatRestore {
    fn header(&self) -> &SessionFormatHeader {
        &self.header
    }

    fn decode_row(&mut self, row_value: SessionFormatJsonValue) -> FormatResult<()> {
        let mut decoder = self
            .decoder
            .take()
            .ok_or_else(|| format_error("Session restore decoder is unavailable"))?;
        let result = decoder.decode_row(row_value, self);
        self.decoder = Some(decoder);
        result
    }

    fn finish(&mut self) -> FormatResult<SessionFormatArtifact> {
        let mut decoder = self
            .decoder
            .take()
            .ok_or_else(|| format_error("Session restore decoder is unavailable"))?;
        let decoded_cut = decoder.finish(self);
        self.decoder = Some(decoder);
        let decoded_cut = decoded_cut?;
        if let Some(predeclared) = self.source_inherited_event_count
            && predeclared != decoded_cut
        {
            return Err(format_error(
                "streaming decoder changed its predeclared inherited cut",
            ));
        }
        let inherited = self.migration.finish()?;
        let artifact = SessionFormatArtifact {
            header: self.header.clone(),
            inherited_event_count: inherited,
            events: self.migration.output.values().to_vec(),
        };
        let restored = match (self.restore_artifact)(artifact) {
            Ok(restored) => restored,
            Err(error) => {
                if self.validation == SessionFormatValidation::Current
                    || matches!(error, SessionFormatError::UnsupportedMigration(_))
                {
                    return Err(error);
                }
                return Err(unsupported(format!(
                    "Session migration from v{} to v{} refuses the transformed artifact: {error}",
                    self.source_version, self.current_version
                )));
            }
        };
        restore_current_version(restored, self.current_version)
    }
}

fn restore_current_version(
    artifact: SessionFormatArtifact,
    current_version: u64,
) -> FormatResult<SessionFormatArtifact> {
    let version = inspect_session_format_version(&artifact.header)?;
    if version != current_version {
        return Err(format_error(format!(
            "current Session restorer returned v{version}; expected v{current_version}"
        )));
    }
    Ok(artifact)
}

/// Compile a build-static physical codec and adjacent migration catalog.
pub fn create_session_format_catalog(
    options: SessionFormatCatalogOptions,
) -> FormatResult<SessionFormatCatalog> {
    if options.current_version > MAX_SAFE_INTEGER {
        return Err(format_error(
            "current Session format version must be a non-negative safe integer",
        ));
    }
    let mut by_from: HashMap<u64, Arc<dyn SessionFormatMigration>> = HashMap::new();
    let mut names = HashSet::new();
    for migration in &options.migrations {
        validate_migration(migration)?;
        if by_from.contains_key(&migration.from_version()) {
            return Err(format_error(format!(
                "Session migration v{}->v{} is duplicated",
                migration.from_version(),
                migration.to_version()
            )));
        }
        if !names.insert(migration.name().to_owned()) {
            return Err(format_error(format!(
                "Session migration name {:?} is duplicated",
                migration.name()
            )));
        }
        by_from.insert(migration.from_version(), migration.clone());
    }
    let mut ordered = Vec::with_capacity(options.current_version as usize);
    for version in 0..options.current_version {
        let Some(migration) = by_from.remove(&version) else {
            return Err(unsupported(format!(
                "Session migration v{version}->v{} is missing",
                version + 1
            )));
        };
        ordered.push(migration);
    }
    if let Some((invalid, _)) = by_from.into_iter().next() {
        return Err(format_error(format!(
            "Session migration from v{invalid} does not lead to current v{}",
            options.current_version
        )));
    }

    let mut codecs = HashMap::new();
    for codec in options.codecs {
        let version = codec.version();
        if version > MAX_SAFE_INTEGER {
            return Err(format_error(
                "Session format codec version must be a non-negative safe integer",
            ));
        }
        if codecs.insert(version, codec).is_some() {
            return Err(format_error(format!(
                "Session format codec v{version} is duplicated"
            )));
        }
    }
    for version in 0..=options.current_version {
        if !codecs.contains_key(&version) {
            return Err(format_error(format!(
                "Session format codec v{version} is missing"
            )));
        }
    }
    if codecs.len() != options.current_version as usize + 1 {
        let invalid = codecs
            .keys()
            .copied()
            .find(|version| *version > options.current_version)
            .unwrap_or(options.current_version + 1);
        return Err(format_error(format!(
            "Session format codec v{invalid} is newer than current v{}",
            options.current_version
        )));
    }

    Ok(SessionFormatCatalog {
        current_version: options.current_version,
        codecs,
        current_encoder: options.current_encoder,
        migrations: ordered,
        restore_current: options.restore_current,
        restore_transformed_current: options.restore_transformed_current,
        restore_current_header: options.restore_current_header,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    fn header(version: u64) -> Value {
        json!({
            "version": version,
            "id": "session-test",
            "createdAt": 10,
            "isSeeded": false,
            "delegationDepth": 0,
        })
    }

    struct TestCodec(u64);

    struct TestDecoder {
        header: Value,
    }

    impl SessionFormatArtifactDecoder for TestDecoder {
        fn header(&self) -> &SessionFormatHeader {
            &self.header
        }

        fn header_inherited_event_count(&self) -> Option<u64> {
            Some(0)
        }

        fn decode_row(
            &mut self,
            row_value: SessionFormatJsonValue,
            context: &mut dyn SessionFormatMigrationContext,
        ) -> FormatResult<()> {
            context.emit_event(row_value)
        }

        fn finish(
            &mut self,
            _context: &mut dyn SessionFormatMigrationContext,
        ) -> FormatResult<u64> {
            Ok(0)
        }
    }

    impl SessionFormatCodec for TestCodec {
        fn version(&self) -> u64 {
            self.0
        }

        fn decode_header(
            &self,
            value: &SessionFormatJsonValue,
        ) -> FormatResult<SessionFormatHeader> {
            if inspect_session_format_version(value)? != self.0 {
                return Err(format_error("wrong test codec version"));
            }
            Ok(value.clone())
        }

        fn create_decoder(
            &self,
            header_value: &SessionFormatJsonValue,
            _recovery: SessionFormatRecovery,
        ) -> FormatResult<Box<dyn SessionFormatArtifactDecoder>> {
            Ok(Box::new(TestDecoder {
                header: self.decode_header(header_value)?,
            }))
        }
    }

    impl SessionFormatCurrentEncoder for TestCodec {
        fn encode_header(
            &self,
            header: &SessionFormatHeader,
            _inherited_event_count: u64,
        ) -> FormatResult<SessionFormatJsonValue> {
            Ok(header.clone())
        }

        fn encode_event(&self, event: &SessionFormatEvent) -> FormatResult<SessionFormatJsonValue> {
            Ok(event.clone())
        }
    }

    struct BumpMigration;

    struct PassStage {
        inherited: Option<u64>,
    }

    impl SessionFormatMigrationStage for PassStage {
        fn header_inherited_event_count(&self) -> Option<u64> {
            self.inherited
        }

        fn transform_event(
            &mut self,
            event: SessionFormatEvent,
            context: &mut dyn SessionFormatMigrationContext,
        ) -> FormatResult<()> {
            context.emit_event(event)
        }

        fn transform_run(
            &mut self,
            run: Box<dyn SessionFormatEventRun>,
            context: &mut dyn SessionFormatMigrationContext,
        ) -> FormatResult<()> {
            for event in run.expand() {
                context.emit_event(event)?;
            }
            Ok(())
        }

        fn finish(
            &mut self,
            _context: &mut dyn SessionFormatMigrationContext,
        ) -> FormatResult<u64> {
            Ok(self.inherited.unwrap_or(0))
        }
    }

    impl SessionFormatMigration for BumpMigration {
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
        ) -> FormatResult<SessionFormatHeader> {
            let mut target = header.clone();
            target["version"] = json!(1);
            Ok(target)
        }

        fn create_stage(
            &self,
            input: SessionFormatMigrationStageInput,
        ) -> FormatResult<Box<dyn SessionFormatMigrationStage>> {
            Ok(Box::new(PassStage {
                inherited: input.source_inherited_event_count,
            }))
        }

        fn validate_target_header(&self, _header: &SessionFormatHeader) -> FormatResult<()> {
            Ok(())
        }
    }

    fn test_catalog() -> FormatResult<SessionFormatCatalog> {
        let restore: SessionFormatArtifactRestorer = Arc::new(Ok);
        let restore_header: SessionFormatHeaderRestorer = Arc::new(Ok);
        create_session_format_catalog(SessionFormatCatalogOptions {
            current_version: 1,
            codecs: vec![Arc::new(TestCodec(0)), Arc::new(TestCodec(1))],
            current_encoder: Arc::new(TestCodec(1)),
            migrations: vec![Arc::new(BumpMigration)],
            restore_current: restore.clone(),
            restore_transformed_current: restore,
            restore_current_header: restore_header,
        })
    }

    #[test]
    fn migrates_headers_and_streams_rows_to_current() -> FormatResult<()> {
        let catalog = test_catalog()?;
        let read = catalog.read_header(&header(0));
        let SessionFormatHeaderReadResult::MigrationRequired {
            header: migrated, ..
        } = read
        else {
            panic!("v0 header must require migration: {read:?}");
        };
        assert_eq!(inspect_session_format_version(&migrated)?, 1);

        let mut restore = catalog.create_restore(
            &header(0),
            SessionFormatRestoreOptions {
                recovery: SessionFormatRecovery::Strict,
                validation: SessionFormatValidation::Current,
            },
        )?;
        assert_eq!(inspect_session_format_version(restore.header())?, 1);
        restore.decode_row(json!({"type":"test/event","seq":0,"time":1,"data":{}}))?;
        let artifact = restore.finish()?;
        assert_eq!(artifact.inherited_event_count, 0);
        assert_eq!(artifact.events.len(), 1);
        assert_eq!(inspect_session_format_version(&artifact.header)?, 1);
        Ok(())
    }

    #[test]
    fn classifies_newer_headers_as_unsupported() -> FormatResult<()> {
        let catalog = test_catalog()?;
        assert!(matches!(
            catalog.read_header(&header(2)),
            SessionFormatHeaderReadResult::Unsupported {
                stored_version: 2,
                target_version: 1,
                ..
            }
        ));
        Ok(())
    }
}
