// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The batch jobs beside `serve`: `cdm init`, `vocab load`, `etl run`,
//! `mapping check`, `mapping logical-model` and `forget`.
//!
//! Each runs on the run path's runtime, does its one job and prints what it
//! did for the operator. No specification governs the job output: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "this module handles JSON documents whose members take any JSON type at its wire"
)]

use crate::config;
use crate::config::Settings;
use crate::etl;

/// Checks the servers `settings` names and prints what each one lacks.
///
/// The exit code is a failure when a thing is missing.
#[expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "the report is the job's output on stdout, and a refusal goes to stderr"
)]
pub(crate) async fn setup_check_command(
    settings: &Settings,
    format: crate::cli::ReportFormat,
) -> std::process::ExitCode {
    let report = Box::pin(crate::setup::check(settings)).await;
    match format {
        crate::cli::ReportFormat::Text => println!("{report}"),
        crate::cli::ReportFormat::Json => match serde_json::to_string_pretty(&report) {
            Ok(text) => println!("{text}"),
            Err(error) => {
                eprintln!("ferrobridge check: {error}");
                return std::process::ExitCode::FAILURE;
            }
        },
    }
    if report.is_complete() {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    }
}

/// Says what forgetting what `command` names removes, and removes it once the operator
/// confirms; returns whether it did.
#[expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "what the job removes is its output on stdout, and that it removed nothing goes to stderr"
)]
pub(crate) async fn forget_command(
    settings: &Settings,
    command: &crate::cli::Forget,
) -> Result<bool, crate::erasure::ErasureError> {
    let (named, order) = crate::erasure::Named::of(command)?;
    let eraser = crate::erasure::Eraser::open(settings).await?;
    println!("{}\n", eraser.asks(&named)?);
    eraser.check(&named).await?;
    println!("{}\n\n{}", named.takes(), crate::erasure::NOT_REACHED);
    if !order.confirm {
        eprintln!("\nNothing was removed. Run the same command with --confirm to remove it.");
        return Ok(false);
    }
    eraser.forget(&named, &order).await?;
    println!(
        "\nDone: the state store holds none of this any more. The answer is the same for what the bridge never knew, so compare what was asked above with what you meant."
    );
    Ok(true)
}

/// Writes the logical model of the schema `schema` of the `OpenAPI` document
/// at `openapi`, with the canonical `url`, to stdout as JSON.
#[expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "the model is the job's output on stdout, and a refusal goes to stderr"
)]
pub(crate) fn logical_model_command(
    openapi: &std::path::Path,
    schema: &str,
    url: &str,
) -> std::process::ExitCode {
    let model = std::fs::read_to_string(openapi)
        .map_err(|error| format!("{} does not read: {error}", openapi.display()))
        .and_then(|text| {
            serde_json::from_str::<serde_json::Value>(&text)
                .map_err(|error| format!("{} is no JSON: {error}", openapi.display()))
        })
        .and_then(|document| {
            crate::structuremap::openapi::logical_model(
                &fhir_types::codec::Value::from_serde_json(document),
                schema,
                url,
            )
            .map_err(|error| error.to_string())
        })
        .and_then(|model| serde_json::to_string_pretty(&model).map_err(|error| error.to_string()));
    match model {
        Ok(text) => {
            println!("{text}");
            std::process::ExitCode::SUCCESS
        }
        Err(reason) => {
            eprintln!("ferrobridge mapping logical-model: {reason}");
            std::process::ExitCode::FAILURE
        }
    }
}

/// Writes the templates of the shipped sets `names` into `directory` and
/// prints each file.
#[expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "the files written are the job's output on stdout, and a refusal goes to stderr"
)]
pub(crate) fn mapping_templates_command(
    directory: &std::path::Path,
    names: &[String],
) -> std::process::ExitCode {
    let written = config::resolve::mappings::shipped(names, true)
        .map_err(|error| error.to_string())
        .and_then(|sets| {
            crate::mappings::shipped::library(&sets)
                .and_then(|library| library.write_to(directory))
                .map_err(|error| ferrohealth_server::run::chain(&error))
        });
    match written {
        Ok(files) => {
            for file in files {
                println!("{}", file.display());
            }
            std::process::ExitCode::SUCCESS
        }
        Err(reason) => {
            eprintln!("ferrobridge mapping templates: {reason}");
            std::process::ExitCode::FAILURE
        }
    }
}

/// Applies the CDM DDL and the bridge schema to the configured database, and
/// prints what it found and did.
///
/// The CDM schema is built in one transaction through `sqlx`, and the bridge
/// schema through the writer's own `tokio-postgres` connection; the two
/// clients never share a pool, and both connect over the TLS the `[cdm]`
/// section settles. A schema that already holds every CDM table is reported
/// and left as it is; one that holds some of them is refused. With
/// `with_constraints`, OHDSI's foreign keys follow in a transaction of their
/// own, so a refusal there leaves the tables in place and names the refused
/// statement.
#[expect(
    clippy::print_stdout,
    reason = "what the job found and did is its output, written to stdout for the operator"
)]
pub(crate) async fn cdm_init_command(
    cdm: &config::CdmSettings,
    with_constraints: bool,
) -> anyhow::Result<()> {
    use anyhow::Context;
    use omop_cdm::database::{self, CONSTRAINTS_FILE, Init};

    async {
        tracing::info!(
            schema = %cdm.schema,
            ssl_mode = %cdm.connection.ssl_mode(),
            ca = cdm.connection.has_ca(),
            "connecting to the CDM database"
        );
        let pool = cdm_pool(cdm, cdm.schema.clone()).await?;
        let outcome = database::init(&pool)
            .await
            .with_context(|| format!("applying the CDM DDL to schema {}", cdm.schema))?;
        match &outcome {
            Init::Created => println!(
                "CDM schema {}: created the CDM {} tables, primary keys and indices (OHDSI {})",
                cdm.schema,
                omop_cdm::CDM_VERSION,
                omop_cdm::CDM_DEFINITIONS_TAG
            ),
            Init::AlreadyInitialised { cdm_versions } if cdm_versions.is_empty() => println!(
                "CDM schema {}: already initialised, every CDM {} table is present and \
                 CDM_SOURCE holds no row; nothing applied",
                cdm.schema,
                omop_cdm::CDM_VERSION
            ),
            Init::AlreadyInitialised { cdm_versions } => println!(
                "CDM schema {}: already initialised, CDM_SOURCE records cdm_version {}; \
                 nothing applied",
                cdm.schema,
                cdm_versions.join(", ")
            ),
        }
        if with_constraints {
            let applied = database::constrain(&pool)
                .await
                .with_context(|| format!("applying {CONSTRAINTS_FILE} to schema {}", cdm.schema))?;
            println!(
                "CDM schema {}: applied the {applied} foreign keys of {CONSTRAINTS_FILE}",
                cdm.schema
            );
        }
        pool.pool().close().await;
        let mut writer = omop_cdm::writer::CdmWriter::connect_with(
            &cdm.connection,
            cdm.schema.clone(),
            cdm.bridge_schema.clone(),
            cdm.person_policy,
        )
        .await
        .context("connecting the CDM writer")?;
        writer
            .init()
            .await
            .with_context(|| format!("creating the bridge schema {}", cdm.bridge_schema))?;
        println!("bridge schema {}: in place", cdm.bridge_schema);
        for foreign in writer
            .foreign_rows()
            .await
            .context("counting the CDM rows the bridge does not own")?
        {
            println!(
                "warning: {} holds {} rows the bridge did not write; one bridge owns the tables \
                 it writes",
                foreign.table, foreign.rows
            );
        }
        tracing::info!(
            schema = %cdm.schema,
            bridge_schema = %cdm.bridge_schema,
            "the CDM schema and the bridge schema are in place"
        );
        Ok(())
    }
    .await
}

/// Loads the Athena vocabulary download in `directory` into the vocabulary
/// tables of `schema` in the configured database, and prints what it wrote.
///
/// Each table is replaced in a transaction of its own
/// ([`omop_cdm::athena::load`]); the files the download carries beside the
/// vocabulary tables are named and left alone.
#[expect(
    clippy::print_stdout,
    reason = "what the job loaded is its output, written to stdout for the operator"
)]
pub(crate) async fn vocab_load_command(
    cdm: &config::CdmSettings,
    directory: &std::path::Path,
    schema: &str,
) -> anyhow::Result<()> {
    use anyhow::Context;
    use omop_cdm::athena::{self, Export};

    let schema = omop_cdm::ddl::SchemaName::new(schema)
        .with_context(|| format!("the schema name {schema}"))?;
    let export = Export::read(directory)?;
    async {
        tracing::info!(
            schema = %schema,
            directory = %directory.display(),
            ssl_mode = %cdm.connection.ssl_mode(),
            "connecting to the CDM database"
        );
        let pool = cdm_pool(cdm, schema.clone()).await?;
        let loaded = athena::load(&pool, &export)
            .await
            .with_context(|| format!("loading the vocabulary into schema {schema}"))?;
        pool.pool().close().await;
        for (table, rows) in loaded.tables() {
            println!("vocabulary schema {schema}: {table} holds {rows} rows");
        }
        for name in export.ignored() {
            println!("vocabulary schema {schema}: {name} is not a vocabulary table, left alone");
        }
        match loaded.vocabulary_version() {
            Some(version) => println!("vocabulary schema {schema}: vocabulary version {version}"),
            None => println!(
                "vocabulary schema {schema}: VOCABULARY holds no `None` row, so the download names no version"
            ),
        }
        Ok(())
    }
    .await
}

/// Runs the OMOP ETL once and prints its report as text and as JSON.
///
/// The job itself is [`etl::job::run`], which a test drives with a
/// configuration of its own.
pub(crate) async fn etl_run_command(
    settings: &Settings,
    options: &etl::RunOptions,
) -> anyhow::Result<()> {
    shown(etl::job::run(settings, options).await)
}

/// Prints the report of a finished run as text and as JSON, and closes with how
/// many records it refused on standard error, also when its record in the run
/// history or its refusals in the failures queue were refused, and returns the
/// job's outcome.
#[expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "the run report and its closing line are the job's output, written for the operator"
)]
fn shown(outcome: Result<etl::report::RunReport, etl::job::JobError>) -> anyhow::Result<()> {
    let (report, refused) = match outcome {
        Ok(report) => (report, None),
        Err(error) => match error.finished() {
            Some(report) => (report.clone(), Some(error)),
            None => return Err(error.into()),
        },
    };
    println!("{report}");
    println!("{}", serde_json::to_string_pretty(&report)?);
    eprintln!("{}", report.closing());
    refused.map_or(Ok(()), |error| Err(error.into()))
}

/// Runs every ported Data Quality Dashboard check against the configured
/// database and prints the result in `format`; returns whether every check
/// passed or did not apply.
#[expect(
    clippy::print_stdout,
    reason = "the check result is the job's output, written to stdout for the operator"
)]
pub(crate) async fn dq_check_command(
    cdm: &config::CdmSettings,
    format: crate::cli::ReportFormat,
) -> anyhow::Result<bool> {
    use anyhow::Context;

    let plan = crate::quality::plan(None).context("planning the checks")?;
    async {
        let pool = cdm_pool(cdm, cdm.schema.clone()).await?;
        let run = crate::quality::run(&pool, &plan).await;
        pool.pool().close().await;
        match format {
            crate::cli::ReportFormat::Text => print!("{run}"),
            crate::cli::ReportFormat::Json => {
                println!("{}", serde_json::to_string_pretty(&run.dashboard_json())?);
            }
        }
        Ok(run.clean())
    }
    .await
}

/// Loads the FHIR resources at `input` into the CDM once and prints the
/// report as text and as JSON.
///
/// The job itself is [`etl::job::run_fhir`].
pub(crate) async fn etl_fhir_command(
    settings: &Settings,
    input: &[std::path::PathBuf],
    extracted: Option<jiff::civil::Date>,
) -> anyhow::Result<()> {
    shown(etl::job::run_fhir(settings, input, extracted).await)
}

/// Opens the one-connection pool a job reads the CDM database `schema`
/// through, over the TLS `[cdm]` settles.
pub(crate) async fn cdm_pool(
    cdm: &config::CdmSettings,
    schema: omop_cdm::ddl::SchemaName,
) -> anyhow::Result<omop_cdm::database::CdmPool> {
    use anyhow::Context;

    let session = cdm.connection.session();
    let pool = omop_cdm::database::CdmPool::connect(
        sqlx::postgres::PgPoolOptions::new()
            .max_connections(1)
            .max_lifetime(session.max_lifetime)
            .idle_timeout(session.idle_timeout),
        cdm.connection
            .pool_options()
            .context("preparing the connection to the CDM database")?,
        schema,
    )
    .await
    .context("connecting to the CDM database")?;
    session
        .held_by(pool.pool())
        .await
        .context("reading the CDM database's session settings back")?;
    Ok(pool)
}

/// Checks the OMOCL literals of `files` against the vocabulary of the `cdm`
/// database.
async fn vocabulary_diagnostics(
    cdm: &config::CdmSettings,
    files: &crate::mappings::tree::Tree,
) -> anyhow::Result<Vec<openehr_mapping_core::diagnostic::Diagnostic>> {
    use anyhow::Context;

    let pool = cdm_pool(cdm, cdm.schema.clone()).await?;
    let resolver = omop_cdm::vocabulary::ConceptResolver::new(pool.clone());
    let diagnostics = crate::check::concept_domains(files, &resolver)
        .await
        .context("looking the literal concepts up in the vocabulary")?;
    pool.pool().close().await;
    Ok(diagnostics)
}

/// Why `mapping check` stopped before it printed a report.
#[derive(Debug, thiserror::Error)]
pub(crate) enum CheckFailure {
    /// The configuration names nothing the check can run over.
    #[error(transparent)]
    Configuration(crate::check::Error),
    /// The check could not run.
    #[error(transparent)]
    Run(anyhow::Error),
}

/// Checks the configured mapping set and prints the report in `format`.
///
/// Returns whether the set is clean. The report goes to stdout and nothing
/// else does, so the JSON form reads as one document.
#[expect(
    clippy::print_stdout,
    reason = "the check report is the job's output, written to stdout for the operator"
)]
pub(crate) async fn mapping_check_command(
    settings: &Settings,
    format: crate::cli::ReportFormat,
    vocabulary: bool,
) -> Result<bool, CheckFailure> {
    use anyhow::Context;

    let needs_cdr = settings.maps_fhir() && settings.mappings.is_none();
    let cdr = match settings.cdr.as_ref() {
        Some(config) if needs_cdr => Some(
            crate::cdr::CdrClient::new(config)
                .context("building the CDR client the templates are fetched through")
                .map_err(CheckFailure::Run)?,
        ),
        _ => None,
    };
    let inputs =
        crate::check::inputs(settings, cdr.as_ref()).map_err(CheckFailure::Configuration)?;
    let mut report = crate::check::check(inputs)
        .await
        .context("checking the mapping set")
        .map_err(CheckFailure::Run)?;
    if vocabulary {
        let cdm = settings.cdm.as_ref().ok_or(CheckFailure::Configuration(
            crate::check::Error::NoVocabulary,
        ))?;
        let files = crate::check::omocl_tree(&inputs)
            .context("reading the OMOCL files")
            .map_err(CheckFailure::Run)?
            .ok_or(CheckFailure::Configuration(
                crate::check::Error::NoVocabulary,
            ))?;
        let diagnostics = vocabulary_diagnostics(cdm, &files)
            .await
            .map_err(CheckFailure::Run)?;
        for diagnostic in diagnostics {
            report = report.with_diagnostic(diagnostic);
        }
    }
    match format {
        crate::cli::ReportFormat::Text => println!("{report}"),
        crate::cli::ReportFormat::Json => println!(
            "{}",
            serde_json::to_string_pretty(&report.to_json())
                .context("rendering the report")
                .map_err(CheckFailure::Run)?
        ),
    }
    Ok(report.is_clean())
}
