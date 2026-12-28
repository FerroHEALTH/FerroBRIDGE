// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `etl run` and `etl fhir` jobs over a resolved configuration.
//!
//! The job reads the OMOCL set from `[mappings] omocl` and the running
//! revision of the console's files, builds the CDR client of `[cdr]`, the
//! concept resolver and the writer over `[cdm]`, then runs once. The binary calls [`run`] and prints the report; a test calls it with a
//! configuration of its own, so both drive the same path. No specification
//! governs the job: our own design.

use crate::config::Settings;
use crate::etl::fhir_omop::values::{ServerMaps, ServerValues};
use crate::etl::mapper::{CdmVocabulary, MapperError, OmoclMapper, read_tree};
use crate::etl::report::RunReport;
use crate::etl::{RunError, RunOptions};
use crate::mappings::files::{Language, Root};
use crate::mappings::revisions::{Console, Revisions};
use crate::mappings::shipped::omop::{self, OmoclSet};
use crate::structuremap::engine::vocabulary::Systems;
use ferrobridge_operator_api::etl::{Run, RunKind, RunVersions, Stop};
use omop_cdm::database::{CdmPool, ConnectError};
use omop_cdm::fields::KeyFields;
use omop_cdm::graph::key::EmptyIdentifier;
use omop_cdm::vocabulary::ConceptResolver;
use omop_cdm::writer::{CdmWriter, error::WriteError, input::RunId};

/// Why `etl run` could not run.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum JobError {
    /// The configuration lacks a section the job needs.
    #[error("`etl run` needs {0}")]
    Missing(&'static str),
    /// The OMOCL mapping set does not load.
    #[error("reading the OMOCL mapping set")]
    Mappings(#[source] MapperError),
    /// The state store, which holds the console's files and the failures queue, did
    /// not open.
    #[error("opening the state store")]
    State(#[source] crate::store::StoreError),
    /// The running revision of the console's files could not be read.
    #[error("reading the running revision of the console's mapping files")]
    Revision(#[source] crate::mappings::revisions::RevisionError),
    /// The CDR client could not be built.
    #[error("building the CDR client the run reads through")]
    Client(#[source] crate::cdr::error::CdrError),
    /// The concept resolver's connection to the CDM database could not be
    /// prepared.
    #[error("preparing the concept resolver's connection to the CDM database")]
    Connection(#[source] omop_cdm::connection::ConnectionError),
    /// The concept resolver could not connect to the CDM database.
    #[error("connecting the concept resolver to the CDM database")]
    Resolver(#[source] ConnectError),
    /// The CDM database does not hold the concept resolver's session settings.
    #[error("the CDM database does not hold the concept resolver's session settings")]
    Session(#[source] omop_cdm::connection::session::SessionError),
    /// The concepts of the CDM's key columns could not be read.
    #[error("reading the concepts of the CDM's key columns")]
    Fields(#[source] omop_cdm::vocabulary::LookupError),
    /// The vocabulary was not asked which code system the guide's concepts
    /// are of.
    #[error("the vocabularies of the guide's code systems could not be read")]
    CodeSystems(#[source] omop_cdm::vocabulary::LookupError),
    /// The release of the loaded vocabulary could not be read.
    #[error("reading the release of the OHDSI vocabulary")]
    Release(#[source] sqlx::Error),
    /// The writer could not connect to the CDM database.
    #[error("connecting the CDM writer")]
    Writer(#[source] WriteError),
    /// The run identifier could not be formed.
    #[error("forming the run identifier")]
    RunId(#[source] EmptyIdentifier),
    /// The start of the run could not be recorded, so it did not begin.
    #[error(
        "recording the start of the run in the run history (after an upgrade, run \
         `ferrobridge cdm init` once against this database)"
    )]
    Begin(#[source] crate::etl::history::RecordError),
    /// The run stopped.
    #[error("running the ETL")]
    Run(#[source] RunError),
    /// The rows the bridge does not own could not be counted.
    #[error("counting the CDM rows the bridge does not own")]
    Foreign(#[source] WriteError),
    /// The quality checks could not be planned.
    #[error("planning the quality checks")]
    Quality(#[source] omop_cdm::quality::plan::PlanError),
    /// The configuration lacks a section `etl fhir` needs.
    #[error("`etl fhir` needs {0}")]
    MissingFhir(&'static str),
    /// The HL7 FHIR to OMOP guide does not load.
    #[error("reading the HL7 FHIR to OMOP guide")]
    Guide(#[source] crate::etl::fhir_omop::guide::GuideError),
    /// The terminology server does not answer the value maps.
    #[error("asking the terminology server for the FHIR to OMOP value maps")]
    Values(#[source] Box<crate::etl::fhir_omop::values::ValueError>),
    /// The FHIR input does not read.
    #[error("reading the FHIR input")]
    Input(#[source] crate::etl::fhir_omop::input::InputError),
    /// The run finished and its report could not be kept in the run history;
    /// the report is carried so it is still shown.
    #[error("keeping the report of run {} in the run history", .report.run_id)]
    Record {
        /// The finished run's report.
        report: Box<RunReport>,
        /// Why it could not be recorded.
        #[source]
        source: crate::etl::history::RecordError,
    },
    /// The run finished and its refusals could not be kept in the failures
    /// queue; the report is carried so it is still shown.
    #[error("keeping the refusals of run {} in the failures queue", .report.run_id)]
    Failures {
        /// The finished run's report.
        report: Box<RunReport>,
        /// Why they could not be kept.
        #[source]
        source: sqlx::Error,
    },
}

impl JobError {
    /// Returns what stopped the run, as the run history names it.
    ///
    /// The error's own text may repeat what the source answered, so the history
    /// keeps the name alone and the log the reason.
    #[must_use]
    pub fn stop(&self) -> Stop {
        match self {
            Self::Client(_) => Stop::Cdr,
            Self::Connection(_)
            | Self::Resolver(_)
            | Self::Session(_)
            | Self::Writer(_)
            | Self::Begin(_)
            | Self::Fields(_)
            | Self::CodeSystems(_)
            | Self::Release(_)
            | Self::Record { .. }
            | Self::Failures { .. } => Stop::Cdm,
            Self::Values(_) => Stop::Terminology,
            Self::Foreign(_) | Self::Quality(_) => Stop::Checks,
            Self::Run(error) => error.stop(),
            Self::Missing(_)
            | Self::MissingFhir(_)
            | Self::Mappings(_)
            | Self::State(_)
            | Self::Revision(_)
            | Self::RunId(_)
            | Self::Guide(_)
            | Self::Input(_) => Stop::Settings,
        }
    }

    /// Returns the report of the run that finished before the error, which a
    /// refused record in the run history or the failures queue carries.
    #[must_use]
    pub fn finished(&self) -> Option<&RunReport> {
        match self {
            Self::Record { report, .. } | Self::Failures { report, .. } => Some(report),
            _ => None,
        }
    }
}

/// Returns the section `etl run` needs and `settings` lacks, the first
/// missing first.
#[must_use]
pub fn missing_section(settings: &Settings) -> Option<&'static str> {
    if settings.etl.is_none() {
        Some("an [etl] section")
    } else if settings
        .etl
        .as_ref()
        .is_some_and(|etl| etl.compositions.is_none())
    {
        Some("[etl] aql")
    } else if settings.cdm.is_none() {
        Some("a [cdm] section")
    } else if settings.cdr.is_none() {
        Some("a [cdr] section")
    } else if !has_omocl(settings) {
        Some("[mappings] omocl")
    } else {
        None
    }
}

/// Whether `settings` name an OMOCL set: `[mappings] omocl`, a shipped one, or
/// the console's files, which the operator API saves when `[state]` is configured.
#[must_use]
pub fn has_omocl(settings: &Settings) -> bool {
    settings.omocl_directory.is_some()
        || !settings.shipped_omocl.is_empty()
        || console_omocl(settings)
}

/// Whether the console's files join the OMOCL set.
pub(crate) fn console_omocl(settings: &Settings) -> bool {
    settings.operator.is_some() && settings.state.is_some()
}

/// Reads the OMOCL set `etl run` maps with: `[mappings] omocl`, then the
/// running revision's console files, read through `store` or a store opened
/// on `[state]`, then the shipped sets.
///
/// The provisioned directory owns a path both hold, as it does in the
/// operator reload (no specification governs this: our own design).
///
/// # Errors
///
/// Returns [`JobError::Mappings`] when a directory cannot be read or the set
/// does not load, [`JobError::State`] when the store does not open and
/// [`JobError::Revision`] when the running revision cannot be read.
pub async fn omocl_set(
    settings: &Settings,
    store: Option<&crate::store::Store>,
) -> Result<omocl::model::load::MappingSet, JobError> {
    let opened;
    let console = match (console_omocl(settings), store, settings.state.as_deref()) {
        (false, _, _) | (true, None, None) => None,
        (true, Some(store), _) => Some(store),
        (true, None, Some(state)) => {
            opened = Box::pin(crate::store::Store::open(state))
                .await
                .map_err(JobError::State)?;
            Some(&opened)
        }
    };
    omocl_read(
        settings.omocl_directory.as_deref(),
        &settings.shipped_omocl,
        console,
    )
    .await
}

/// Reads the OMOCL set of the provisioned `directory` and, when `console`
/// is given, of the running revision of the console's files it keeps, over the
/// `shipped` sets.
///
/// # Errors
///
/// Returns [`JobError::Mappings`] when a directory cannot be read or the set
/// does not load, and [`JobError::Revision`] when the running revision cannot
/// be read.
pub async fn omocl_read(
    directory: Option<&std::path::Path>,
    shipped: &[OmoclSet],
    console: Option<&crate::store::Store>,
) -> Result<omocl::model::load::MappingSet, JobError> {
    let roots: Vec<Root> = directory
        .iter()
        .map(|directory| Root::new(Language::Omocl, directory.to_path_buf()))
        .collect();
    let console = match console {
        Some(store) => Revisions::new(store)
            .console()
            .await
            .map_err(JobError::Revision)?,
        None => Console::default(),
    };
    let sources = crate::mappings::files::sources(&roots, console.files(), None).map_err(
        |crate::walk::Error { path, source }| {
            JobError::Mappings(MapperError::Read { path, source })
        },
    )?;
    if shipped.contains(&OmoclSet::Library) {
        tracing::info!(
            left_out = omop::left_out()
                .iter()
                .map(|(path, _)| *path)
                .collect::<Vec<_>>()
                .join(","),
            "the published OMOCL library runs without some of its files"
        );
    }
    let files = omop::below(sources.omocl, directory, shipped);
    read_tree(&files, directory).map_err(JobError::Mappings)
}

/// Runs the OMOP ETL once over `settings` and returns its report.
///
/// The OMOCL set is read before any upstream is called, so a mapping that
/// does not load refuses the start. The run carries a fresh UUID as its
/// identifier ([`run_id`]).
///
/// # Errors
///
/// Returns [`JobError::Missing`] naming the first section the configuration
/// lacks, [`JobError::Mappings`] when the OMOCL set does not load,
/// [`JobError::Client`] when the CDR client cannot be built, and the errors
/// of [`execute`].
pub async fn run(settings: &Settings, options: &RunOptions) -> Result<RunReport, JobError> {
    let missing = || JobError::Missing(missing_section(settings).unwrap_or("its configuration"));
    let (Some(etl), Some(cdm), Some(cdr), true) = (
        settings.etl.as_ref(),
        settings.cdm.as_ref(),
        settings.cdr.as_ref(),
        has_omocl(settings),
    ) else {
        return Err(missing());
    };
    let store = opened(settings).await?;
    let set = omocl_set(settings, store.as_ref()).await?;
    let client = crate::cdr::CdrClient::new(cdr).map_err(JobError::Client)?;
    let report = Box::pin(execute(
        (etl, cdm, &client),
        set,
        options,
        Start::now(run_id()?),
    ))
    .await?;
    queued(store.as_ref(), report, Some(options)).await
}

/// Opens the state store of `settings`, `None` without `[state]`.
///
/// # Errors
///
/// Returns [`JobError::State`] when the store does not open.
async fn opened(settings: &Settings) -> Result<Option<crate::store::Store>, JobError> {
    match settings.state.as_deref() {
        Some(state) => Box::pin(crate::store::Store::open(state))
            .await
            .map(Some)
            .map_err(JobError::State),
        None => Ok(None),
    }
}

/// Keeps the refusals of the finished run `report` in the failures queue of
/// `store`, when the bridge keeps one, and returns the report.
///
/// The run read what `options` says or, with none, the files it was given.
///
/// # Errors
///
/// Returns [`JobError::Failures`], carrying the report, when the queue
/// refuses the write.
pub async fn queued(
    store: Option<&crate::store::Store>,
    report: RunReport,
    options: Option<&RunOptions>,
) -> Result<RunReport, JobError> {
    let Some(store) = store else {
        return Ok(report);
    };
    let kept = match options {
        Some(options) => crate::failures::ran(store.pool(), &report, options).await,
        None => crate::failures::loaded(store.pool(), &report).await,
    };
    match kept {
        Ok(()) => Ok(report),
        Err(source) => Err(JobError::Failures {
            report: Box::new(report),
            source,
        }),
    }
}

/// Returns a fresh run identifier, a random version 4 UUID.
///
/// # Errors
///
/// Returns [`JobError::RunId`] when the identifier is refused.
#[expect(
    clippy::disallowed_methods,
    reason = "an identifier minted here is random by design and keys no ordered index, a random version 4 UUID"
)]
pub fn run_id() -> Result<RunId, JobError> {
    RunId::new(uuid::Uuid::new_v4().to_string()).map_err(JobError::RunId)
}

/// Runs the OMOP ETL `start` begins once over `etl` and `cdm`, reading through
/// `client` and mapping with `set`.
///
/// The run history has the run when it begins, and again with its report or with
/// what stopped it.
///
/// The concept resolver and the writer open their own connections to the
/// `[cdm]` database, over the TLS the configuration settled; the two clients
/// never share a pool.
///
/// # Errors
///
/// Returns the connection variants when a client cannot be connected,
/// [`JobError::Run`] when the run stops, and the [`JobError`] of the step
/// that closes the run.
pub async fn execute(
    (etl, cdm, client): (
        &crate::config::EtlSettings,
        &crate::config::CdmSettings,
        &crate::cdr::CdrClient,
    ),
    set: omocl::model::load::MappingSet,
    options: &RunOptions,
    mut start: Start,
) -> Result<RunReport, JobError> {
    let retries = options.retry.as_ref().map(|retry| retry.of.clone());
    let kind = RunKind::Compositions;
    let (mut writer, run) = begin((etl, cdm), (kind, retries), &mut start).await?;
    let outcome = Box::pin(async {
        let (mapper, pool) = mapper(etl, cdm, set).await?;
        let versions = versions(&pool, None).await?;
        let mut report = crate::etl::run(etl, options, client, &mut writer, &mapper, &start.run_id)
            .await
            .map_err(JobError::Run)?;
        report.vocabulary_misses = mapper.vocabulary().misses();
        report.versions = Some(versions);
        close_run(&writer, (etl, &pool), report, (kind, start.started)).await
    })
    .await;
    ended((etl, cdm), writer, run, outcome).await
}

/// A run about to begin: its id, its start, and who waits until the run
/// history shows it.
#[derive(Debug)]
pub struct Start {
    /// The run's identifier.
    pub run_id: RunId,
    /// When it starts.
    pub started: jiff::Timestamp,
    /// Told once the run history shows the run.
    pub begun: Option<tokio::sync::oneshot::Sender<()>>,
}

impl Start {
    /// Returns the start of a run `run_id` now, which nobody waits for.
    #[must_use]
    pub fn now(run_id: RunId) -> Self {
        Self {
            run_id,
            started: jiff::Timestamp::now(),
            begun: None,
        }
    }
}

/// Opens the CDM writer of the run `start` begins and records it as going on,
/// before it reads anything, so a run nobody could see never starts.
///
/// # Errors
///
/// Returns [`JobError::Writer`] when the writer cannot connect and
/// [`JobError::Begin`] when the history refuses the record, as it does until
/// `ferrobridge cdm init` brought the bridge schema to this release's shape.
async fn begin(
    (etl, cdm): (&crate::config::EtlSettings, &crate::config::CdmSettings),
    (kind, retries): (RunKind, Option<String>),
    start: &mut Start,
) -> Result<(CdmWriter, Run), JobError> {
    let writer = open_writer(etl, cdm).await?;
    writer
        .hold_run(&start.run_id)
        .await
        .map_err(|source| JobError::Begin(crate::etl::history::RecordError::Write(source)))?;
    let run = crate::etl::history::begun(&start.run_id, kind, start.started, retries);
    crate::etl::history::record(&writer, &run)
        .await
        .map_err(JobError::Begin)?;
    if let Some(begun) = start.begun.take() {
        // NOTE: no specification governs this: our own design; a request that gave up waiting
        // leaves nobody to tell, and the run goes on in the history it is in.
        let _told = begun.send(());
    }
    Ok((writer, run))
}

/// Records the run `run` as broken off by `stop`, through `writer` or, when its
/// connection closed, a new one. A record that fails is logged, and the run is
/// then shown as one that never ended.
async fn broke_off(
    (etl, cdm): (&crate::config::EtlSettings, &crate::config::CdmSettings),
    writer: Option<CdmWriter>,
    run: Run,
    stop: Stop,
) {
    let id = run.id.clone();
    let run = crate::etl::history::broken(run, stop, jiff::Timestamp::now());
    let recorded = async {
        let writer = match writer {
            Some(writer) if !writer.is_closed() => writer,
            _ => open_writer(etl, cdm).await?,
        };
        crate::etl::history::record(&writer, &run)
            .await
            .map_err(JobError::Begin)
    };
    if let Err(error) = recorded.await {
        tracing::error!(
            run = id,
            reason = %crate::indicators::reason(&error),
            "the end of a run that broke off could not be recorded"
        );
    }
}

/// Records the run a launcher stopped, since another replica took its lease.
pub(crate) async fn lost(
    sections: (&crate::config::EtlSettings, &crate::config::CdmSettings),
    (run_id, started): (&RunId, jiff::Timestamp),
    options: &RunOptions,
) {
    let retries = options.retry.as_ref().map(|retry| retry.of.clone());
    let run = crate::etl::history::begun(run_id, RunKind::Compositions, started, retries);
    broke_off(sections, None, run, Stop::Lease).await;
}

/// Returns `outcome`, the end of the run `run`, once a run that broke off is
/// recorded so.
async fn ended(
    sections: (&crate::config::EtlSettings, &crate::config::CdmSettings),
    writer: CdmWriter,
    run: Run,
    outcome: Result<RunReport, JobError>,
) -> Result<RunReport, JobError> {
    if let Err(ref error) = outcome
        && error.finished().is_none()
    {
        broke_off(sections, Some(writer), run, error.stop()).await;
    }
    outcome
}

/// Returns the versions a run is made with: the release of the vocabulary
/// `pool` reads, as it is before the run, and `guide` for a run of its maps.
///
/// # Errors
///
/// Returns [`JobError::Release`] when the release cannot be read.
async fn versions(pool: &CdmPool, guide: Option<&str>) -> Result<RunVersions, JobError> {
    let vocabulary = omop_cdm::athena::release(pool)
        .await
        .map_err(JobError::Release)?;
    if vocabulary.is_none() {
        tracing::warn!("the loaded OHDSI vocabulary names no release, so the run records none");
    }
    Ok(RunVersions {
        software: crate::build_info::VERSION.to_owned(),
        cdm: omop_cdm::CDM_VERSION.to_owned(),
        vocabulary,
        guide: guide.map(str::to_owned),
    })
}

/// Opens the CDM writer a run writes through, pseudonymising when `[cdm]`
/// names a pseudonymiser.
///
/// # Errors
///
/// Returns [`JobError::Writer`] when the writer cannot connect.
async fn open_writer(
    etl: &crate::config::EtlSettings,
    cdm: &crate::config::CdmSettings,
) -> Result<CdmWriter, JobError> {
    let mut writer = CdmWriter::connect_with(
        &cdm.connection,
        cdm.schema.clone(),
        cdm.bridge_schema.clone(),
        cdm.person_policy,
    )
    .await
    .map_err(JobError::Writer)?
    .in_time_zone(etl.time_zone.iana_name().unwrap_or_default());
    if let Some(ref pseudonymiser) = cdm.pseudonymiser {
        writer = writer.pseudonymise(pseudonymiser.clone());
    }
    Ok(writer)
}

/// Finishes a run: counts the foreign rows, runs the quality checks `etl`
/// asks for over `pool` and records the report of `kind` started at
/// `started`.
///
/// # Errors
///
/// Returns the [`JobError`] of the step that failed.
async fn close_run(
    writer: &CdmWriter,
    (etl, pool): (&crate::config::EtlSettings, &CdmPool),
    mut report: RunReport,
    (kind, started): (RunKind, jiff::Timestamp),
) -> Result<RunReport, JobError> {
    report.started = Some(started.to_string());
    foreign_step(writer, &mut report).await?;
    quality_step(etl, pool, &mut report).await?;
    keep(writer, report, kind, started).await
}

/// Records the finished run `report`, of `kind` and started at `started`,
/// in the run history of the bridge schema `writer` writes, and returns it.
///
/// # Errors
///
/// Returns [`JobError::Record`], carrying the report, when the record is
/// refused.
async fn keep(
    writer: &CdmWriter,
    report: RunReport,
    kind: RunKind,
    started: jiff::Timestamp,
) -> Result<RunReport, JobError> {
    let run = crate::etl::history::document(&report, kind, started, jiff::Timestamp::now());
    match crate::etl::history::record(writer, &run).await {
        Ok(()) => Ok(report),
        Err(source) => Err(JobError::Record {
            report: Box::new(report),
            source,
        }),
    }
}

/// Returns the OMOCL mapper over `set`, its concept resolver connected to
/// the `[cdm]` database ([`vocabulary`]), and the resolver's pool.
///
/// # Errors
///
/// As [`vocabulary`].
pub(crate) async fn mapper(
    etl: &crate::config::EtlSettings,
    cdm: &crate::config::CdmSettings,
    set: omocl::model::load::MappingSet,
) -> Result<(OmoclMapper<CdmVocabulary>, CdmPool), JobError> {
    let pool = vocabulary(cdm).await?;
    let mapper = OmoclMapper::new(
        set,
        CdmVocabulary::new(ConceptResolver::new(pool.clone())),
        etl.aliases.clone(),
    );
    Ok((mapper, pool))
}

/// Returns the pool the concept resolver reads the `[cdm]` database's
/// vocabulary through, over the TLS the configuration settled.
///
/// # Errors
///
/// Returns [`JobError::Connection`] and [`JobError::Resolver`] when the
/// connection cannot be prepared or opened, and [`JobError::Session`] when
/// the database does not hold its session settings.
pub(crate) async fn vocabulary(cdm: &crate::config::CdmSettings) -> Result<CdmPool, JobError> {
    let session = cdm.connection.session();
    let pool = CdmPool::connect(
        sqlx::postgres::PgPoolOptions::new()
            .max_connections(2)
            .max_lifetime(session.max_lifetime)
            .idle_timeout(session.idle_timeout),
        cdm.connection
            .pool_options()
            .map_err(JobError::Connection)?,
        cdm.schema.clone(),
    )
    .await
    .map_err(JobError::Resolver)?;
    session
        .held_by(pool.pool())
        .await
        .map_err(JobError::Session)?;
    Ok(pool)
}

/// Counts the rows of the CDM tables the writer assigns the ids of that no
/// side-table entry owns, adds them to `report` and warns once per table.
async fn foreign_step(writer: &CdmWriter, report: &mut RunReport) -> Result<(), JobError> {
    for foreign in writer.foreign_rows().await.map_err(JobError::Foreign)? {
        // NOTE: no specification governs this: our own design; the bridge assumes it owns
        // the id space of the tables it writes, so another load's rows are a warning.
        tracing::warn!(
            table = foreign.table,
            rows = foreign.rows,
            "a CDM table holds rows the bridge did not write"
        );
        report
            .foreign_rows
            .insert(foreign.table.to_owned(), foreign.rows);
    }
    Ok(())
}

/// Runs the quality checks over the tables `report` names when `etl` asks
/// for them, and adds their verdicts to it.
async fn quality_step(
    etl: &crate::config::EtlSettings,
    pool: &CdmPool,
    report: &mut RunReport,
) -> Result<(), JobError> {
    if etl.quality_checks {
        let written = report.rows.keys().cloned().collect();
        let plan = crate::quality::plan(Some(&written)).map_err(JobError::Quality)?;
        // NOTE: no specification governs this: our own design; a failed check never rolls
        // the committed load back, it is reported.
        report.quality = Some(crate::quality::run(pool, &plan).await.verdicts());
    }
    Ok(())
}

/// Returns the section `etl fhir` needs and `settings` lacks, the first
/// missing first.
#[must_use]
pub fn missing_fhir_section(settings: &Settings) -> Option<&'static str> {
    if settings.etl.is_none() {
        Some("an [etl] section")
    } else if settings
        .etl
        .as_ref()
        .is_some_and(|etl| etl.source.is_none())
    {
        Some(
            "[etl] source, the name of the system whose resources it loads, for example \"clinic-a\"",
        )
    } else if settings.cdm.is_none() {
        Some("a [cdm] section")
    } else if settings.fhir_omop_directory.is_none() {
        Some("[mappings] fhir_omop")
    } else if settings.terminology.is_none() {
        Some("a [terminology] section, whose server translates the FHIR value sets")
    } else {
        None
    }
}

/// Returns `guide` reading each code system as `stated` says, and a system it
/// does not state as the guide's own maps and the loaded `CONCEPT` table say
/// together. A system the two read differently is read as stated, and logged.
///
/// # Errors
///
/// Returns [`JobError::CodeSystems`] when the vocabulary does not answer.
async fn reading(
    guide: crate::etl::fhir_omop::guide::Guide,
    stated: &Systems,
    vocabulary: &ConceptResolver,
) -> Result<crate::etl::fhir_omop::guide::Guide, JobError> {
    let held = vocabulary
        .codes(&guide.evidence().concepts())
        .await
        .map_err(JobError::CodeSystems)?;
    let settled = guide.evidence().settled(&held);
    for (system, says, shows) in stated.disagreements(&settled) {
        tracing::warn!(
            system,
            stated = says,
            vocabulary = shows,
            "[etl.code_systems] states another vocabulary than the loaded one shows; the stated one is used"
        );
    }
    Ok(guide.reading(settled.overridden(stated)))
}

/// Runs `etl fhir` once over the FHIR resources at `input` and returns its
/// report.
///
/// The guide loads from `[mappings] fhir_omop` and the input reads before
/// the database is reached; each `translate` is answered from the `[cdm]`
/// database's vocabulary, or by the `[terminology]` server when it reads one
/// of the value maps. The server shows it holds each map before the database
/// is reached.
/// `extracted` is the day the input left its source, and the day the run
/// starts when it is `None`.
///
/// # Errors
///
/// Returns [`JobError::MissingFhir`] naming the first section the
/// configuration lacks, [`JobError::Guide`] when the guide does not load,
/// [`JobError::Input`] when the input does not read, [`JobError::Values`]
/// when the terminology server does not answer the value maps, the connection
/// variants when a client cannot connect, and [`JobError::Run`] when the run
/// stops.
pub async fn run_fhir(
    settings: &Settings,
    input: &[std::path::PathBuf],
    extracted: Option<jiff::civil::Date>,
) -> Result<RunReport, JobError> {
    let missing =
        || JobError::MissingFhir(missing_fhir_section(settings).unwrap_or("its configuration"));
    let (Some(etl), Some(cdm), Some(directory), Some(terminology)) = (
        settings.etl.as_ref(),
        settings.cdm.as_ref(),
        settings.fhir_omop_directory.as_deref(),
        settings.terminology.as_ref(),
    ) else {
        return Err(missing());
    };
    let extracted =
        extracted.unwrap_or_else(|| etl.time_zone.to_datetime(jiff::Timestamp::now()).date());
    let guide = crate::etl::fhir_omop::guide::Guide::load(directory).map_err(JobError::Guide)?;
    let mut resources = Vec::new();
    for path in input {
        resources.extend(crate::etl::fhir_omop::input::read(path).map_err(JobError::Input)?);
    }
    let maps = ServerMaps::connect(terminology)
        .await
        .map_err(|error| JobError::Values(Box::new(error)))?;
    let pool = vocabulary(cdm).await?;
    let versions = versions(&pool, Some(guide.version())).await?;
    let resolver = ConceptResolver::new(pool.clone());
    let guide = reading(guide, &etl.code_systems, &resolver).await?;
    let values = ServerValues {
        maps,
        vocabulary: resolver.clone(),
        fields: KeyFields::read(&pool).await.map_err(JobError::Fields)?,
    };
    let concepts = CdmVocabulary::new(resolver);
    let store = opened(settings).await?;
    let mut start = Start::now(run_id()?);
    let kind = RunKind::Fhir;
    let (mut writer, run) = begin((etl, cdm), (kind, None), &mut start).await?;
    let outcome = Box::pin(async {
        let mut report = crate::etl::fhir_omop::run(
            &resources,
            &guide,
            (&concepts, &values),
            (etl, extracted),
            &mut writer,
            &start.run_id,
        )
        .await
        .map_err(JobError::Run)?;
        report.vocabulary_misses = concepts.misses();
        report.versions = Some(versions);
        close_run(&writer, (etl, &pool), report, (kind, start.started)).await
    })
    .await;
    let report = ended((etl, cdm), writer, run, outcome).await?;
    queued(store.as_ref(), report, None).await
}
