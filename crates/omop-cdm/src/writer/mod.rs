// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The CDM writer: one composition's record graph per transaction, through
//! binary `COPY`, with the natural-key side table that makes a re-run replace
//! its rows.
//!
//! Every CDM v5.4 primary key is a 32-bit `integer`, so the writer assigns
//! ids from one PostgreSQL sequence per table and records, in a schema of its
//! own beside the CDM, which natural key holds which id: the [`RecordKey`]
//! of each row, the `ehr_id` of each person, the key of each visit, the links
//! of each composition, and a watermark naming the version of each composition
//! last committed. [`CdmWriter::commit`] deletes the rows an earlier version
//! of the composition wrote, writes the new ones under the same ids, and
//! advances the watermark, all in one transaction, so a failure leaves the
//! database as it was. [`CdmWriter::remove`] deletes a composition's rows,
//! links and watermark in one transaction the same way ([`removal`]). The
//! `PERSON` row belongs to the person: either kind of transaction keeps it
//! while a composition writes it or any row of the person remains, and the
//! newest version that writes it rewrites its columns. The side table keeps
//! the columns of each writer, so when the newest writer is removed or stops
//! writing the row, the newest writer that remains rewrites it. A row whose
//! person has no `PERSON` row gets the placeholder [`person`] writes, or is
//! refused, under the writer's [`PersonPolicy`].
//!
//! The rows cross into PostgreSQL through binary `COPY` into a temporary
//! staging table whose `integer` columns are binary and whose other columns
//! are text; one `INSERT ... SELECT` then casts dates, datetimes and floats
//! from their text, so this crate does no calendar or decimal arithmetic
//! (<https://www.postgresql.org/docs/16/sql-copy.html>).
//!
//! No specification governs any of this: our own design (the CDM leaves keys
//! and provenance to the ETL, <https://ohdsi.github.io/CommonDataModel/cdm54.html>).

pub mod error;
pub mod foreign;
pub mod input;
pub mod origin;
pub mod person;
pub mod pseudonym;
pub mod removal;
mod shared;
pub mod side_table;
pub mod stage;

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};

use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use tokio_postgres::Client;
use tokio_postgres::Transaction;
use tokio_postgres::error::SqlState;

use crate::connection::CdmConnection;
use crate::connection::SERVER_VERSION_QUERY;
use crate::connection::supported;
use crate::ddl::SchemaName;
use crate::graph;
use crate::graph::RecordGraph;
use crate::graph::key::RecordKey;
use crate::graph::key::Visit;
use crate::graph::key::VisitKey;
use crate::graph::report::Report;
use crate::graph::row::Reference;

use crate::writer::error::Step;
use crate::writer::error::WriteError;
use crate::writer::input::PersonPolicy;
use crate::writer::input::RunId;
use crate::writer::input::VisitConcepts;
use crate::writer::person::person_id;
use crate::writer::person::record_rows;
use crate::writer::person::restore_rows;
use crate::writer::pseudonym::Pseudonymiser;
use crate::writer::side_table::Ids;
use crate::writer::side_table::allocate;
use crate::writer::side_table::assign_ids;
use crate::writer::side_table::bridge_ddl;
use crate::writer::side_table::delete_earlier;
use crate::writer::side_table::earlier_rows;
use crate::writer::side_table::record_keys;
use crate::writer::side_table::replace_rows;
use crate::writer::side_table::retire_deaths;
use crate::writer::side_table::retire_persons;
use crate::writer::side_table::write_links;
use crate::writer::stage::Staged;
use crate::writer::stage::copy_rows;
use crate::writer::stage::stage_graph;
use crate::writer::stage::stage_row;

/// The version of a composition last committed, and the run that did it.
#[derive(Debug, Clone, PartialEq)]
pub struct Watermark {
    version_uid: ObjectVersionId,
    run_id: RunId,
}

impl Watermark {
    /// Returns the version committed.
    #[must_use]
    pub fn version_uid(&self) -> &ObjectVersionId {
        &self.version_uid
    }

    /// Returns the run that committed it.
    #[must_use]
    pub fn run_id(&self) -> &RunId {
        &self.run_id
    }
}

/// Returns the watermark whose `version_uid` and `run_id` are the first two
/// columns of `row`.
fn watermark_of(row: &tokio_postgres::Row) -> Result<Watermark, WriteError> {
    let version: String = row.try_get(0).map_err(database(Step::Read))?;
    let run: String = row.try_get(1).map_err(database(Step::Read))?;
    Ok(Watermark {
        version_uid: ObjectVersionId::new(version.as_str()).map_err(|source| {
            WriteError::Version {
                value: version.clone(),
                source,
            }
        })?,
        run_id: RunId::new(run)?,
    })
}

/// Returns the date shift of the person of `key` and the source value its
/// visit is written with, both under `pseudonymiser` when there is one.
fn visit_identity(pseudonymiser: Option<&Pseudonymiser>, key: &VisitKey) -> (i32, String) {
    let source = key.source().as_str();
    match pseudonymiser {
        Some(p) => (p.shift(key.ehr_id().value()), p.pseudonym(source)),
        None => (0, source.to_owned()),
    }
}

/// Returns the refusal of `step`, or the exhaustion of `table`'s sequence.
fn database(step: Step) -> impl FnOnce(tokio_postgres::Error) -> WriteError {
    move |source| match step {
        Step::Allocate(table)
            if source.code() == Some(&SqlState::SEQUENCE_GENERATOR_LIMIT_EXCEEDED) =>
        {
            WriteError::SequenceExhausted { table, source }
        }
        step => WriteError::Database { step, source },
    }
}

/// Returns `name` as a quoted PostgreSQL identifier.
///
/// Every name the writer quotes is a CDM table or column from the generated
/// metadata, so none carries a double quote; quoting keeps `note_nlp.offset`,
/// a reserved word, a column name.
fn quoted(name: &str) -> String {
    format!("\"{name}\"")
}

/// Writes record graphs, visits and the derived tables into one CDM schema.
///
/// The writer holds one `tokio-postgres` connection of its own, never a
/// connection of a pool another client uses, because a composition's
/// statements must share its transaction.
#[derive(Debug)]
pub struct CdmWriter {
    client: Client,
    connection: tokio::task::JoinHandle<Result<(), tokio_postgres::Error>>,
    cdm: SchemaName,
    bridge: SchemaName,
    policy: PersonPolicy,
    pseudonymiser: Option<Pseudonymiser>,
    /// The time zone the rows are written in.
    zone: Option<String>,
    /// How many watermark queries this writer sent.
    watermark_queries: AtomicU64,
}

impl Drop for CdmWriter {
    fn drop(&mut self) {
        self.connection.abort();
    }
}

impl CdmWriter {
    /// Connects to the PostgreSQL database `url` names, writing the CDM
    /// tables of schema `cdm` and keeping the side table in schema `bridge`.
    ///
    /// The URL's `sslmode` is honoured as [`CdmConnection::new`] reads it,
    /// with no CA configured; [`CdmWriter::connect_with`] takes one.
    ///
    /// # Errors
    ///
    /// Returns [`WriteError::Url`] when the URL is refused, and
    /// [`WriteError::Connect`] when the database cannot be reached, refuses
    /// the login, or fails the TLS handshake.
    pub async fn connect(
        url: &str,
        cdm: SchemaName,
        bridge: SchemaName,
        policy: PersonPolicy,
    ) -> Result<Self, WriteError> {
        Self::connect_with(&CdmConnection::new(url, None)?, cdm, bridge, policy).await
    }

    /// Connects to the database `connection` names, over the TLS it settles.
    ///
    /// # Errors
    ///
    /// Returns [`WriteError::Connect`] when the database cannot be reached,
    /// refuses the login, or fails the TLS handshake,
    /// [`WriteError::Database`] when its version cannot be read, and
    /// [`WriteError::UnsupportedServer`] when it runs a PostgreSQL older than
    /// [`MINIMUM_SERVER_VERSION`](crate::connection::MINIMUM_SERVER_VERSION),
    /// and [`WriteError::Session`] when it does not hold the session
    /// settings `connection` sends.
    pub async fn connect_with(
        connection: &CdmConnection,
        cdm: SchemaName,
        bridge: SchemaName,
        policy: PersonPolicy,
    ) -> Result<Self, WriteError> {
        let (config, tls) = connection.writer();
        let session = *connection.session();
        let (client, connection) = config
            .connect(tls)
            .await
            .map_err(|source| WriteError::Connect { source })?;
        let connection = tokio::spawn(connection);
        let found: i32 = client
            .query_one(SERVER_VERSION_QUERY, &[])
            .await
            .and_then(|row| row.try_get(0))
            .map_err(|source| WriteError::Database {
                step: Step::ServerVersion,
                source,
            })?;
        supported(found)?;
        let held = client
            .query(crate::connection::session::SESSION_QUERY, &[])
            .await
            .and_then(|rows| {
                rows.iter()
                    .map(|row| Ok((row.try_get(0)?, row.try_get(1)?)))
                    .collect::<Result<Vec<(String, String)>, tokio_postgres::Error>>()
            })
            .map_err(|source| WriteError::Database {
                step: Step::Session,
                source,
            })?;
        session.verify(&held)?;
        Ok(Self {
            client,
            connection,
            cdm,
            bridge,
            policy,
            pseudonymiser: None,
            zone: None,
            watermark_queries: AtomicU64::new(0),
        })
    }

    /// Returns the writer with every later write pseudonymised by
    /// `pseudonymiser`: each column that links a row back to its source
    /// carries a keyed pseudonym, the columns that name a provider or an
    /// address are NULL, and every date of a person moves by the person's
    /// shift ([`pseudonym`]).
    #[must_use]
    pub fn pseudonymise(mut self, pseudonymiser: Pseudonymiser) -> Self {
        self.pseudonymiser = Some(pseudonymiser);
        self
    }

    /// Returns the writer recording `zone`, an IANA name, as the time zone the
    /// dates and datetimes of every later commit are written in.
    ///
    /// A CDM `datetime` carries no zone, so the bridge schema says which one it
    /// is, and [`CdmWriter::time_zones`] returns it.
    #[must_use]
    pub fn in_time_zone(mut self, zone: impl Into<String>) -> Self {
        self.zone = Some(zone.into());
        self
    }

    /// Returns the CDM schema.
    #[must_use]
    pub fn cdm_schema(&self) -> &SchemaName {
        &self.cdm
    }

    /// Returns the bridge schema.
    #[must_use]
    pub fn bridge_schema(&self) -> &SchemaName {
        &self.bridge
    }

    /// Returns whether the connection has closed, after which every call
    /// fails.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.client.is_closed()
    }

    /// Returns, for every CDM table whose ids the writer assigns, how many
    /// rows no entry of the side table owns, leaving out the tables with
    /// none.
    ///
    /// Such rows were loaded by something other than this bridge, and an id
    /// among them can collide with one the writer assigns next.
    ///
    /// # Errors
    ///
    /// Returns [`WriteError::Database`] with [`Step::Survey`] when PostgreSQL
    /// refuses a count, as it does before [`CdmWriter::init`] has run.
    pub async fn foreign_rows(&self) -> Result<Vec<foreign::ForeignRows>, WriteError> {
        foreign::count(&self.client, &self.cdm, &self.bridge).await
    }

    /// Marks the run `run_id` as going on for as long as this connection is open,
    /// so a reader of the history tells it from one whose process is gone.
    ///
    /// # Errors
    ///
    /// Returns [`WriteError::Database`] with [`Step::RecordRun`] when
    /// PostgreSQL refuses the lock.
    pub async fn hold_run(&self, run_id: &RunId) -> Result<(), WriteError> {
        crate::runs::hold(&self.client, run_id).await
    }

    /// Records the run `run` in the run history of the bridge schema, replacing
    /// an earlier record of the same run.
    ///
    /// # Errors
    ///
    /// Returns [`WriteError::Database`] with [`Step::RecordRun`] when
    /// PostgreSQL refuses the record, as it does before [`CdmWriter::init`]
    /// has created the run table or for a timestamp that is no RFC 3339
    /// instant.
    pub async fn record_run(&self, run: &crate::runs::RunRecord<'_>) -> Result<(), WriteError> {
        crate::runs::record(&self.client, &self.bridge, run).await
    }

    /// Returns the client and the CDM schema, for the derivations.
    pub(crate) fn parts(&mut self) -> (&mut Client, &SchemaName) {
        (&mut self.client, &self.cdm)
    }

    /// Creates the bridge schema, its tables and one id sequence per CDM
    /// table, leaving whatever already exists and bringing a bridge schema an
    /// earlier release created to this release's shape.
    ///
    /// # Errors
    ///
    /// Returns [`WriteError::Database`] with [`Step::Init`] when PostgreSQL
    /// refuses a statement; nothing is left behind.
    pub async fn init(&mut self) -> Result<(), WriteError> {
        let transaction = self
            .client
            .transaction()
            .await
            .map_err(database(Step::Begin))?;
        transaction
            .batch_execute(&bridge_ddl(&self.bridge))
            .await
            .map_err(database(Step::Init))?;
        transaction.commit().await.map_err(database(Step::Commit))
    }

    /// Returns the watermark of the versioned composition, when one was
    /// committed.
    ///
    /// # Errors
    ///
    /// Returns [`WriteError::Database`] when the side table cannot be read,
    /// [`WriteError::Identifier`] when it holds an empty run id, and
    /// [`WriteError::Version`] when its version is no `OBJECT_VERSION_ID`.
    pub async fn watermark(
        &self,
        versioned_object_uid: &HierObjectId,
    ) -> Result<Option<Watermark>, WriteError> {
        self.watermark_queries.fetch_add(1, Ordering::Relaxed);
        let row = self
            .client
            .query_opt(
                &format!(
                    "SELECT version_uid, run_id FROM {}.watermark WHERE versioned_object_uid = $1",
                    self.bridge
                ),
                &[&versioned_object_uid.value()],
            )
            .await
            .map_err(database(Step::Read))?;
        row.map(|row| watermark_of(&row)).transpose()
    }

    /// Returns the watermark of every versioned composition of
    /// `versioned_object_uids` that one was committed for, by its identifier,
    /// in one query that binds the identifiers as one parameter.
    ///
    /// # Errors
    ///
    /// Returns what [`CdmWriter::watermark`] returns.
    pub async fn watermarks(
        &self,
        versioned_object_uids: &[&HierObjectId],
    ) -> Result<BTreeMap<String, Watermark>, WriteError> {
        if versioned_object_uids.is_empty() {
            return Ok(BTreeMap::new());
        }
        let ids: Vec<&str> = versioned_object_uids.iter().map(|id| id.value()).collect();
        self.watermark_queries.fetch_add(1, Ordering::Relaxed);
        let rows = self
            .client
            .query(
                &format!(
                    "SELECT version_uid, run_id, versioned_object_uid FROM {}.watermark
                     WHERE versioned_object_uid = ANY($1)",
                    self.bridge
                ),
                &[&ids],
            )
            .await
            .map_err(database(Step::Read))?;
        rows.iter()
            .map(|row| {
                let id: String = row.try_get(2).map_err(database(Step::Read))?;
                Ok((id, watermark_of(row)?))
            })
            .collect()
    }

    /// Returns how many watermark queries this writer has sent.
    #[must_use]
    pub fn watermark_queries(&self) -> u64 {
        self.watermark_queries.load(Ordering::Relaxed)
    }

    /// Commits the record graph of one composition version and returns its
    /// report, completed with what was written.
    ///
    /// In one transaction: the rows and links an earlier version of the
    /// composition wrote are deleted, every row gets the id its natural key
    /// held before or a new one from its table's sequence, references are
    /// resolved, the rows and both directions of every link are copied in,
    /// and the watermark names this version and `run`. Committing the same
    /// graph again writes the same rows under the same ids.
    ///
    /// The same transaction records the FHIR resource `origin` the graph was
    /// mapped from, when there is one ([`origin`]).
    ///
    /// # Errors
    ///
    /// Returns [`WriteError::NoTimeZone`] when the writer names no time zone,
    /// [`WriteError::SequenceExhausted`] when a table has no id left,
    /// [`WriteError::UnknownPerson`], [`WriteError::UnknownVisit`] and
    /// [`WriteError::UnknownRow`] for a reference that does not resolve,
    /// [`WriteError::SideTable`] for a side table this writer did not write,
    /// and [`WriteError::Database`] for any statement PostgreSQL refuses. In
    /// every case the transaction is rolled back and nothing of the
    /// composition is written.
    pub async fn commit(
        &mut self,
        graph: &RecordGraph,
        run: &RunId,
        origin: Option<&origin::ResourceOrigin>,
    ) -> Result<Report, WriteError> {
        let Self {
            client,
            cdm,
            bridge,
            policy,
            pseudonymiser,
            zone,
            ..
        } = self;
        let zone = zone.as_ref().ok_or(WriteError::NoTimeZone)?;
        let transaction = client.transaction().await.map_err(database(Step::Begin))?;
        let source = graph.source();
        let versioned_object_uid = source.versioned_object_uid().value();

        // NOTE: PostgreSQL docs, 9.28.10 "Advisory Lock Functions": a
        // transaction-level lock serializes two runs over one composition.
        transaction
            .execute(
                "SELECT pg_advisory_xact_lock(hashtextextended($1, 0))",
                &[&versioned_object_uid],
            )
            .await
            .map_err(database(Step::Lock))?;

        let earlier = earlier_rows(&transaction, bridge, versioned_object_uid).await?;
        let deleted =
            delete_earlier(&transaction, cdm, bridge, versioned_object_uid, &earlier).await?;

        let ids = assign_ids(&transaction, bridge, graph, &earlier).await?;
        // NOTE: no specification governs this: our own design; the newest version that writes
        // a PERSON or DEATH row rewrites its columns, and a kept row of either is replaced.
        replace_rows(&transaction, cdm, &ids, "person").await?;
        replace_rows(&transaction, cdm, &ids, "death").await?;
        let mut report = graph.report().clone();
        let mut resolver = Resolver {
            transaction: &transaction,
            cdm,
            bridge,
            policy: *policy,
            pseudonymiser: pseudonymiser.as_ref(),
            persons: written_persons(&ids),
            ids: &ids,
        };
        let tables = stage_graph(&mut resolver, graph, &mut report).await?;
        record_keys(&transaction, bridge, graph, &ids).await?;
        for (table, rows) in tables.values() {
            copy_rows(&transaction, cdm, table, rows).await?;
        }
        let links = write_links(&transaction, cdm, bridge, graph, &ids).await?;
        report.record_links(links);
        let writes: BTreeSet<i32> = written_persons(&ids).into_values().collect();
        let recorded: Vec<i32> = writes.iter().copied().collect();
        record_rows(
            &transaction,
            cdm,
            bridge,
            "person",
            versioned_object_uid,
            &recorded,
        )
        .await?;
        let stopped: Vec<i32> = deleted.written.difference(&writes).copied().collect();
        restore_rows(&transaction, cdm, bridge, "person", &stopped).await?;
        let deaths: BTreeSet<i32> = written_rows(&ids, "death").into_iter().collect();
        let recorded: Vec<i32> = deaths.iter().copied().collect();
        record_rows(
            &transaction,
            cdm,
            bridge,
            "death",
            versioned_object_uid,
            &recorded,
        )
        .await?;
        let stopped: Vec<i32> = deleted.deaths.difference(&deaths).copied().collect();
        restore_rows(&transaction, cdm, bridge, "death", &stopped).await?;
        retire_deaths(&transaction, cdm, bridge, &deleted.deaths).await?;
        retire_persons(&transaction, cdm, bridge, &deleted.persons).await?;

        if let Some(origin) = origin {
            origin::record(&transaction, bridge, versioned_object_uid, origin).await?;
        }
        transaction
            .execute(
                &format!(
                    "INSERT INTO {bridge}.watermark
                        (versioned_object_uid, ehr_id, version_uid, run_id, time_zone,
                         committed_at)
                     VALUES ($1, $2, $3, $4, $5, now())
                     ON CONFLICT (versioned_object_uid) DO UPDATE SET
                        ehr_id = EXCLUDED.ehr_id, version_uid = EXCLUDED.version_uid,
                        run_id = EXCLUDED.run_id, time_zone = EXCLUDED.time_zone,
                        committed_at = EXCLUDED.committed_at"
                ),
                &[
                    &versioned_object_uid,
                    &source.ehr_id().value(),
                    &source.version_uid().value(),
                    &run.as_str(),
                    zone,
                ],
            )
            .await
            .map_err(database(Step::Watermark))?;
        transaction.commit().await.map_err(database(Step::Commit))?;
        Ok(report)
    }

    /// Writes the derived visits whose person has a row, and returns what became
    /// of all of them.
    ///
    /// Each visit keeps the id its key held before, or takes a new one from
    /// the `visit_occurrence` sequence; its earlier row is replaced. The
    /// person comes from the EHR under the writer's [`PersonPolicy`]: under
    /// [`PersonPolicy::Existing`] a visit of an EHR with no `PERSON` row is not
    /// written and is named in the answer. All visits commit in one transaction.
    ///
    /// # Errors
    ///
    /// Returns [`WriteError::SequenceExhausted`] when the sequence has no id left,
    /// and [`WriteError::Database`] for a statement PostgreSQL refuses; the
    /// transaction is rolled back in every case.
    pub async fn write_visits(
        &mut self,
        visits: &[Visit],
        concepts: VisitConcepts,
    ) -> Result<VisitsWritten, WriteError> {
        let Self {
            client,
            cdm,
            bridge,
            policy,
            pseudonymiser,
            ..
        } = self;
        let table = graph::row::cdm_table("visit_occurrence")?;
        let transaction = client.transaction().await.map_err(database(Step::Begin))?;
        let mut ids = Vec::with_capacity(visits.len());
        let mut rows = Vec::with_capacity(visits.len());
        let mut without_person = Vec::new();
        for visit in visits {
            let key = visit.key();
            let person = person_id(
                &transaction,
                cdm,
                bridge,
                key.ehr_id(),
                *policy,
                pseudonymiser.as_ref(),
            )
            .await;
            let person = match person {
                Ok(person) => person,
                Err(WriteError::UnknownPerson { .. }) => {
                    without_person.push(key.clone());
                    continue;
                }
                Err(error) => return Err(error),
            };
            let id = visit_id(&transaction, bridge, key).await?;
            let (shift, source) = visit_identity(pseudonymiser.as_ref(), key);
            ids.push(id);
            rows.push(
                stage_row(
                    table,
                    BTreeMap::from([
                        ("visit_occurrence_id", Staged::Integer(Some(id))),
                        ("person_id", Staged::Integer(Some(person))),
                        (
                            "visit_concept_id",
                            Staged::Integer(Some(concepts.visit_concept_id)),
                        ),
                        (
                            "visit_start_date",
                            Staged::Text(Some(visit.start().as_str().to_owned())),
                        ),
                        (
                            "visit_start_datetime",
                            Staged::Text(visit.start_datetime().map(|at| at.as_str().to_owned())),
                        ),
                        (
                            "visit_end_date",
                            Staged::Text(Some(visit.end().as_str().to_owned())),
                        ),
                        (
                            "visit_end_datetime",
                            Staged::Text(visit.end_datetime().map(|at| at.as_str().to_owned())),
                        ),
                        (
                            "visit_type_concept_id",
                            Staged::Integer(Some(concepts.visit_type_concept_id)),
                        ),
                        ("visit_source_value", Staged::Text(Some(source))),
                    ]),
                )
                .shifted(shift),
            );
        }
        transaction
            .execute(
                &format!("DELETE FROM {cdm}.visit_occurrence WHERE visit_occurrence_id = ANY($1)"),
                &[&ids],
            )
            .await
            .map_err(database(Step::Delete(table.name)))?;
        let written = copy_rows(&transaction, cdm, table, &rows).await?;
        transaction.commit().await.map_err(database(Step::Commit))?;
        Ok(VisitsWritten {
            rows: written,
            without_person,
        })
    }
}

/// Returns the `visit_occurrence_id` of the visit `key` names, a new one from the
/// sequence when it has none.
async fn visit_id(
    transaction: &Transaction<'_>,
    bridge: &SchemaName,
    key: &VisitKey,
) -> Result<i32, WriteError> {
    let found = transaction
        .query_opt(
            &format!(
                "SELECT visit_occurrence_id FROM {bridge}.visit
                 WHERE ehr_id = $1 AND visit_source = $2"
            ),
            &[&key.ehr_id().value(), &key.source().as_str()],
        )
        .await
        .map_err(database(Step::Read))?;
    if let Some(row) = found {
        return row.try_get(0).map_err(database(Step::Read));
    }
    let id = allocate(transaction, bridge, "visit_occurrence").await?;
    transaction
        .execute(
            &format!(
                "INSERT INTO {bridge}.visit (ehr_id, visit_source, visit_occurrence_id)
                 VALUES ($1, $2, $3)"
            ),
            &[&key.ehr_id().value(), &key.source().as_str(), &id],
        )
        .await
        .map_err(database(Step::Record))?;
    Ok(id)
}

/// What became of the visits [`CdmWriter::write_visits`] was given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisitsWritten {
    /// How many rows were written.
    pub rows: u64,
    /// The visits not written, since their person has no `PERSON` row.
    pub without_person: Vec<VisitKey>,
}

/// Returns the `person_id` of every person whose `PERSON` row `ids` holds, by
/// `ehr_id`: those rows are the graph's own, so no placeholder stands in.
fn written_persons(ids: &Ids<'_>) -> BTreeMap<String, i32> {
    ids.iter()
        .filter(|((table, _), _)| *table == "person")
        .map(|((_, key), id)| (key.ehr_id().value().to_owned(), *id))
        .collect()
}

/// Returns the `person_id` of every row of `table` that `ids` holds, a
/// person-keyed table whose id is its person's.
fn written_rows(ids: &Ids<'_>, table: &str) -> Vec<i32> {
    ids.iter()
        .filter(|((written, _), _)| *written == table)
        .map(|(_, id)| *id)
        .collect()
}

/// Resolves the references of one commit.
struct Resolver<'a, 't> {
    transaction: &'a Transaction<'t>,
    cdm: &'a SchemaName,
    bridge: &'a SchemaName,
    policy: PersonPolicy,
    pseudonymiser: Option<&'a Pseudonymiser>,
    persons: BTreeMap<String, i32>,
    ids: &'a BTreeMap<(&'static str, &'a RecordKey), i32>,
}

impl Resolver<'_, '_> {
    /// Returns the id `reference` names in the table `target`.
    async fn resolve(&mut self, reference: &Reference, target: &str) -> Result<i32, WriteError> {
        match reference {
            Reference::Person(ehr_id) => {
                if let Some(id) = self.persons.get(ehr_id.value()) {
                    return Ok(*id);
                }
                let id = person_id(
                    self.transaction,
                    self.cdm,
                    self.bridge,
                    ehr_id,
                    self.policy,
                    self.pseudonymiser,
                )
                .await?;
                self.persons.insert(ehr_id.value().to_owned(), id);
                Ok(id)
            }
            Reference::Visit(key) => {
                let found = self
                    .transaction
                    .query_opt(
                        &format!(
                            "SELECT visit_occurrence_id FROM {}.visit
                             WHERE ehr_id = $1 AND visit_source = $2",
                            self.bridge
                        ),
                        &[&key.ehr_id().value(), &key.source().as_str()],
                    )
                    .await
                    .map_err(database(Step::Read))?;
                match found {
                    Some(row) => row.try_get(0).map_err(database(Step::Read)),
                    None => Err(WriteError::UnknownVisit { key: key.clone() }),
                }
            }
            Reference::Provider(source) => {
                // NOTE: no specification governs this: our own design; a PROVIDER no mapping writes
                // is made by the writer from its source, with only its id and source value set.
                shared::provider_id(
                    self.transaction,
                    self.cdm,
                    self.bridge,
                    source,
                    self.pseudonymiser,
                )
                .await
            }
            Reference::VisitDetail(key) => {
                shared::visit_detail_id(
                    self.transaction,
                    self.cdm,
                    self.bridge,
                    key,
                    self.pseudonymiser,
                )
                .await
            }
            Reference::Event(table, key) => self.mapped_row(table, key).await,
            Reference::Row(key) => {
                // NOTE: OMOP CDM v5.4, <https://ohdsi.github.io/CommonDataModel/cdm54.html#visit_occurrence>:
                // `visit_occurrence_id`, like `person_id`, `visit_detail_id` and `provider_id`, names
                // the row's id, so a mapped row resolves by its natural key or the commit is refused.
                self.mapped_row(target, key).await
            }
        }
    }

    /// Returns the id of the mapped row `key` names in `target`: a row of this
    /// commit, or one an earlier commit recorded.
    async fn mapped_row(&self, target: &str, key: &RecordKey) -> Result<i32, WriteError> {
        let table = graph::row::cdm_table(target)?;
        if let Some(id) = self.ids.get(&(table.name, key)) {
            return Ok(*id);
        }
        let found = self
            .transaction
            .query_opt(
                &format!(
                    "SELECT surrogate_id FROM {}.record
                     WHERE versioned_object_uid = $1 AND archetype_root_path = $2
                       AND occurrence_path = $3 AND cdm_table = $4
                       AND mapping = $5 AND entry = $6 AND branch = $7",
                    self.bridge
                ),
                &[
                    &key.versioned_object_uid().value(),
                    &key.archetype_root_path().as_str(),
                    &key.occurrence_path().as_str(),
                    &table.name,
                    &key.discriminator().mapping().as_str(),
                    &i32::from(key.discriminator().entry()),
                    &i32::from(key.discriminator().branch()),
                ],
            )
            .await
            .map_err(database(Step::Read))?;
        match found {
            Some(row) => row.try_get(0).map_err(database(Step::Read)),
            None => Err(WriteError::UnknownRow {
                table: table.name,
                key: Box::new(key.clone()),
            }),
        }
    }
}
