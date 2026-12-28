// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The OMOP ETL run over the CDR: read, map, commit, then derive.
//!
//! The run reads the configured AQL page by page, maps each composition to
//! its record graph, commits it whole, and rebuilds the derived tables at the
//! end (no specification governs the run: our own design).
//!
//! The composition query selects each composition whole beside its
//! `ehr_id` and `version_uid`, and optionally its `versioned_object_uid`;
//! the runner reads the template the composition names from the CDR once
//! per run, validates the composition against it, ties it to its derived
//! visit ([`tie`]), and hands it to a [`Mapper`]. A composition the
//! mapper or the writer refuses is rolled back and reported, and the run goes
//! on; a CDR or database that stops answering ends the run with a typed
//! error. A resumed run skips every composition whose watermark names the
//! version the query answered. After the compositions, every composition an
//! earlier run committed and this run did not read is checked with the CDR,
//! and one it reports deleted loses its rows ([`deletions`]). No
//! specification governs the run: our own design, over openEHR ITS-REST
//! 1.1.0 `POST /query/aql` with `offset` and `fetch` paging.

#![expect(
    clippy::disallowed_types,
    reason = "the ETL reads openEHR result sets and canonical JSON from the CDR"
)]

pub mod deletions;
mod drafts;
pub mod dry_run;
pub mod fhir_omop;
pub mod history;
pub mod incremental;
pub mod job;
pub mod launch;
pub mod mapper;
pub mod report;
pub mod tie;
pub mod visits;

use crate::aql::{CheckedQuery, SINCE_PARAMETER};
use crate::cdr::CdrClient;
use crate::cdr::query::{KeysetError, PageSize, QueryPageError};
use crate::config::EtlSettings;
use crate::etl::deletions::{CheckError, Sweep};
use crate::etl::report::{Persons, RunReport};
use crate::etl::tie::{Tie, Windows};
use ferrobridge_operator_api::etl::{Stop, SweepMode};
use futures_util::StreamExt;
use omop_cdm::derived;
use omop_cdm::graph::{RecordGraph, key::Source, key::VisitKey, report::Refusal};
use omop_cdm::writer::removal::VisitScope;
use omop_cdm::writer::{CdmWriter, error::WriteError, input::RunId};
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_its::rest::generated::query::AdhocQueryExecute;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_rm::v1_2::common::archetyped::archetyped::Archetyped;
use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::sync::Arc;

/// What a mapper is handed besides the composition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MappingContext {
    /// The configured `*_type_concept_id`.
    pub type_concept_id: i32,
    /// The zone every date and datetime is written in.
    pub zone: jiff::tz::TimeZone,
}

/// One composition version, validated against its template, for a mapper.
#[derive(Debug)]
pub struct SourceComposition<'a> {
    /// The composition version.
    pub source: Source,
    /// The composition.
    pub composition: &'a CanonicalComposition,
    /// The index of the template it was validated against.
    pub template: &'a WebTemplateIndex,
    /// The derived visit the composition belongs to, when the run ties it
    /// to one ([`tie`]).
    pub visit: Option<&'a VisitKey>,
    /// The configured context.
    pub context: MappingContext,
}

/// Maps one composition to the record graph the writer commits.
///
/// A mapper refuses a whole composition with a [`Refusal`]; a record it
/// refuses inside a composition it records in the graph's report instead.
pub trait Mapper {
    /// Maps `composition`.
    fn map(
        &self,
        composition: &SourceComposition<'_>,
    ) -> impl Future<Output = Result<RecordGraph, Refusal>>;
}

/// How one run reads the CDR.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunOptions {
    /// Skips every composition whose watermark names the version the query
    /// answers.
    pub resume: bool,
    /// The value bound to the composition query's `$since` parameter.
    pub since: Option<String>,
    /// The earlier run whose refused compositions this run maps again, and
    /// only those.
    pub retry: Option<Retry>,
}

/// The compositions a retry maps again: the ones an earlier run refused.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Retry {
    /// The run whose refusals are retried.
    pub of: String,
    /// The versioned object ids of its refused compositions.
    pub compositions: BTreeSet<String>,
}

impl Retry {
    /// Returns the retry of the run `run`: every composition it refused.
    #[must_use]
    pub fn of(run: &ferrobridge_operator_api::etl::Run) -> Self {
        Self {
            of: run.id.clone(),
            // NOTE: no specification governs this: our own design; a refused row that
            // named no composition holds nothing a retry could read again.
            compositions: run
                .refusals
                .iter()
                .filter_map(|refusal| refusal.composition.clone())
                .collect(),
        }
    }
}

/// A run that could not go on.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RunError {
    /// `--since` was given to a query without `$since`, or withheld from a
    /// query that names it.
    #[error("{0}")]
    Since(&'static str),
    /// The CDR refused or failed a page of the composition query.
    #[error("the CDR did not answer the composition query")]
    Compositions(#[source] Box<KeysetError>),
    /// The CDR refused or failed a page of the visit query.
    #[error("the CDR did not answer the visit query")]
    Visits(#[source] Box<KeysetError>),
    /// The visit query could not be narrowed to the EHRs a pass touched.
    #[error("the visit query could not be narrowed to the EHRs a pass touched")]
    Narrowed(#[source] Box<crate::aql::AqlError>),
    /// The CDR did not say which versions are drafts, or what stands below
    /// them.
    #[error("the CDR did not say which finished versions stand below the drafts")]
    Drafts(#[source] Box<crate::cdr::drafts::DraftError>),
    /// The CDR did not answer a template fetch.
    #[error("the CDR did not serve a template the compositions name")]
    Template(#[source] Box<crate::mappings::Error>),
    /// The CDR could not say whether a composition an earlier run committed
    /// is deleted.
    #[error("the CDR did not say whether the composition {composition} is deleted")]
    Deletion {
        /// The versioned composition.
        composition: String,
        /// Why the check failed.
        #[source]
        source: Box<CheckError>,
    },
    /// The CDR did not answer the existence query of the deletion sweep.
    #[error("the CDR did not answer which compositions it still holds")]
    Presence(#[source] Box<QueryPageError>),
    /// `[etl] aql` names no composition query, which `etl run` reads by.
    #[error("`etl run` needs [etl] aql, the composition query")]
    NoQuery,
    /// An earlier release keyed the FHIR rows of the database by their type and id
    /// alone, so a load would write them again beside the old ones.
    #[error(
        "an earlier release keyed the FHIR rows of this database without their source: make the \
         CDM and its bridge schema again, and load the data again"
    )]
    EarlierKeys,
    /// `[etl] source` is not set, which `etl fhir` needs.
    #[error("`etl fhir` needs [etl] source, the name of the system it loads")]
    NoSource,
    /// The rows of the database are written in another time zone.
    #[error(
        "the rows of this database are written in the time zone {held}, and [etl] time_zone \
         is {configured}: one database holds one zone"
    )]
    TimeZone {
        /// The zone the earlier loads wrote in.
        held: String,
        /// The configured zone.
        configured: String,
    },
    /// The terminology server did not answer a value a FHIR resource states.
    #[error("a value of the FHIR input could not be translated")]
    Value(#[source] Box<fhir_omop::values::ValueError>),
    /// The CDM database refused the visits, a derivation, or a read, or its
    /// connection closed.
    #[error("the CDM database stopped the run")]
    Database(#[source] WriteError),
}

impl RunError {
    /// Returns what stopped the run, as the run history names it.
    #[must_use]
    pub const fn stop(&self) -> Stop {
        match self {
            Self::Compositions(_)
            | Self::Visits(_)
            | Self::Drafts(_)
            | Self::Template(_)
            | Self::Deletion { .. }
            | Self::Presence(_) => Stop::Cdr,
            Self::Database(_) => Stop::Cdm,
            Self::Value(_) => Stop::Terminology,
            Self::Since(_)
            | Self::Narrowed(_)
            | Self::NoQuery
            | Self::EarlierKeys
            | Self::NoSource
            | Self::TimeZone { .. } => Stop::Settings,
        }
    }
}

/// Returns the request for `query`, with `$since` bound when given.
fn request(query: &CheckedQuery, since: Option<&str>) -> AdhocQueryExecute {
    AdhocQueryExecute {
        q: query.text().to_owned(),
        offset: None,
        fetch: None,
        query_parameters: since.map(|since| {
            BTreeMap::from([(
                String::from(SINCE_PARAMETER),
                serde_json::Value::String(since.to_owned()),
            )])
        }),
        additional_properties: BTreeMap::new(),
    }
}

/// Returns the text of cell `projection` of a composition row.
fn cell<'r>(
    query: &CheckedQuery,
    row: &'r [serde_json::Value],
    projection: &'static str,
) -> Result<&'r serde_json::Value, Refusal> {
    query
        .column(projection)
        .and_then(|position| row.get(position))
        .filter(|value| !value.is_null())
        .ok_or_else(|| Refusal::new(format!("the composition row carries no `{projection}`")))
}

/// Returns the text of cell `projection`.
fn text<'r>(
    query: &CheckedQuery,
    row: &'r [serde_json::Value],
    projection: &'static str,
) -> Result<&'r str, Refusal> {
    cell(query, row, projection)?
        .as_str()
        .ok_or_else(|| Refusal::new(format!("the composition row's `{projection}` is no text")))
}

/// Reads the composition version a row names.
///
/// The versioned object is the `object_id` part of the `version_uid` (openEHR RM
/// Common 1.1.0, `OBJECT_VERSION_ID`); a `versioned_object_uid` the query selects
/// must name the same one.
fn source(query: &CheckedQuery, row: &[serde_json::Value]) -> Result<Source, Refusal> {
    let ehr = text(query, row, "ehr_id")?;
    let version = text(query, row, "version_uid")?;
    let ehr_id = HierObjectId::new(ehr)
        .map_err(|error| Refusal::new(format!("the ehr_id `{ehr}`: {error}")))?;
    let version_uid = ObjectVersionId::new(version)
        .map_err(|error| Refusal::new(format!("the version_uid `{version}`: {error}")))?;
    let source = Source::new(ehr_id, version_uid);
    if query.column("versioned_object_uid").is_some() {
        let selected = text(query, row, "versioned_object_uid")?;
        if source.versioned_object_uid().value() != selected {
            return Err(Refusal::new(format!(
                "the version_uid `{version}` is no version of `{selected}`"
            )));
        }
    }
    Ok(source)
}

/// The templates one run has read from the CDR, by identifier.
pub(crate) type Templates = BTreeMap<String, Arc<WebTemplateIndex>>;

/// Returns the index of the template `composition` names, reading it from
/// the CDR on first use.
async fn template_of(
    cdr: &CdrClient,
    templates: &mut Templates,
    composition: &serde_json::Value,
) -> Result<Result<Arc<WebTemplateIndex>, Refusal>, RunError> {
    let Some(details) = composition.get("archetype_details") else {
        return Ok(Err(Refusal::new(
            "the composition names no archetype_details.template_id",
        )));
    };
    let details = match openehr_its::json::from_canonical_value::<Archetyped>(details) {
        Ok(details) => details,
        Err(error) => {
            return Ok(Err(Refusal::new(format!(
                "the composition's archetype_details do not read as ARCHETYPED: {error}"
            ))));
        }
    };
    let Some(template) = details.template_id.as_ref().map(|id| id.value.as_str()) else {
        return Ok(Err(Refusal::new(
            "the composition names no archetype_details.template_id",
        )));
    };
    if let Some(index) = templates.get(template) {
        return Ok(Ok(Arc::clone(index)));
    }
    match crate::mappings::template_index(cdr, template).await {
        Ok(index) => {
            let index = Arc::new(index);
            templates.insert(template.to_owned(), Arc::clone(&index));
            Ok(Ok(index))
        }
        Err(error @ crate::mappings::Error::TemplateFetch { .. }) => {
            Err(RunError::Template(Box::new(error)))
        }
        Err(error) => Ok(Err(Refusal::new(ferrohealth_server::run::chain(&error)))),
    }
}

/// Reads every row of `query` from the CDR.
async fn rows(
    cdr: &CdrClient,
    query: &CheckedQuery,
    parameters: BTreeMap<String, serde_json::Value>,
    page: PageSize,
) -> Result<Vec<Vec<serde_json::Value>>, Box<KeysetError>> {
    let mut first = request(query, None);
    if !parameters.is_empty() {
        first.query_parameters = Some(parameters);
    }
    let stream = cdr.query_aql_keyset_rows(first, query.keyset(), page);
    let mut stream = std::pin::pin!(stream);
    let mut rows = Vec::new();
    while let Some(row) = stream.next().await {
        rows.push(row.map_err(Box::new)?);
    }
    Ok(rows)
}

/// Runs the ETL once: the visits, every composition the query answers, the
/// deletions the CDR confirms (a full run only; an incremental run sweeps
/// none), then the derived tables.
///
/// # Errors
///
/// Returns [`RunError::Since`] when `--since` and the query disagree,
/// [`RunError::Compositions`] and [`RunError::Visits`] when the CDR refuses a
/// page, [`RunError::Template`] when it does not answer a template fetch,
/// [`RunError::Presence`] when it does not answer the sweep's existence query,
/// [`RunError::Deletion`] when it cannot say whether a composition is
/// deleted, and [`RunError::Database`] when the CDM database refuses the
/// visits, a watermark read, a removal or a derivation, or closes its
/// connection. A composition refused on its own is reported and never ends
/// the run.
pub async fn run<M: Mapper>(
    settings: &EtlSettings,
    options: &RunOptions,
    cdr: &CdrClient,
    writer: &mut CdmWriter,
    mapper: &M,
    run_id: &RunId,
) -> Result<RunReport, RunError> {
    let Some(query) = settings.compositions.as_ref() else {
        return Err(RunError::NoQuery);
    };
    match (
        options.since.is_some(),
        query.names_parameter(SINCE_PARAMETER),
    ) {
        (true, false) => {
            return Err(RunError::Since(
                "--since was given and the composition query names no $since",
            ));
        }
        (false, true) => {
            return Err(RunError::Since(
                "the composition query names $since and no --since was given",
            ));
        }
        _ => {}
    }
    one_zone(settings, writer).await?;
    let mut report = RunReport::new(run_id.as_str());
    report.retries = options.retry.as_ref().map(|retry| retry.of.clone());
    let visited = read_visits(settings, cdr, writer, &mut report, VisitScope::All).await?;
    let windows = visited.as_ref().map(|visited| &visited.windows);

    let context = MappingContext {
        type_concept_id: settings.type_concept_id,
        zone: settings.time_zone.clone(),
    };
    let mut templates = Templates::new();
    let mut met = Met::default();
    let stream = cdr.query_aql_keyset_rows(
        request(query, options.since.as_deref()),
        query.keyset(),
        settings.page_size,
    );
    let mut stream = std::pin::pin!(stream);
    let size = usize::try_from(settings.page_size.get()).unwrap_or(usize::MAX);
    let batch = Batch {
        query,
        resume: options.resume,
        retry: options.retry.as_ref(),
        context,
        windows,
        step: Step {
            cdr,
            mapper,
            run_id,
        },
    };
    let mut page = Vec::new();
    loop {
        let (ended, failed) = fill(&mut stream, &mut page, size, &mut report).await;
        // NOTE: no specification governs this: our own design; a page's commits
        // run in a future of their own, so the run's future stays small.
        Box::pin(compositions(
            &batch,
            &page,
            &mut templates,
            &mut met,
            writer,
            &mut report,
        ))
        .await?;
        if let Some(error) = failed {
            return Err(error);
        }
        if ended {
            break;
        }
    }
    Box::pin(below_drafts(
        &batch,
        (settings, options.since.as_deref()),
        &mut templates,
        &mut met,
        writer,
        &mut report,
    ))
    .await?;

    // NOTE: no specification governs this: our own design; an incremental run or a retry
    // reads only some compositions, so every other watermark would look missing.
    if options.retry.is_some() {
        report.deletions.mode = SweepMode::SkippedRetry;
    } else if options.since.is_some() {
        report.deletions.mode = SweepMode::SkippedIncremental;
    } else {
        let sweep = Sweep {
            policy: settings.deletions,
            batch: settings.page_size.get(),
            seen: &met.seen,
        };
        deletions::sweep(&sweep, cdr, writer, &mut report).await?;
    }
    let answered = visited
        .as_ref()
        .and_then(|visited| visited.answered.as_deref());
    derive(settings, writer, &mut report, answered).await?;
    Ok(report)
}

/// What every page of a run's compositions is read with.
struct Batch<'a, M> {
    /// The composition query.
    query: &'a CheckedQuery,
    /// Whether a composition whose watermark names its version is skipped.
    resume: bool,
    /// The compositions a retry maps again, every other one skipped.
    retry: Option<&'a Retry>,
    /// The configured context.
    context: MappingContext,
    /// The derived visits, when the run derives them.
    windows: Option<&'a Windows>,
    /// The CDR, the mapper and the run.
    step: Step<'a, M>,
}

/// Commits the finished version below each draft the run met, and leaves out
/// the drafts with none.
async fn below_drafts<M: Mapper>(
    batch: &Batch<'_, M>,
    (settings, since): (&EtlSettings, Option<&str>),
    templates: &mut Templates,
    met: &mut Met,
    writer: &mut CdmWriter,
    report: &mut RunReport,
) -> Result<(), RunError> {
    let parameters = since
        .map(|since| {
            (
                String::from(SINCE_PARAMETER),
                serde_json::Value::String(since.to_owned()),
            )
        })
        .into_iter()
        .collect();
    let below = drafts::below(
        batch.step.cdr,
        batch.query,
        std::mem::take(&mut met.drafts),
        &parameters,
        settings.page_size,
    )
    .await
    .map_err(|error| RunError::Drafts(Box::new(error)))?;
    let size = usize::try_from(settings.page_size.get()).unwrap_or(usize::MAX);
    for page in below.rows.chunks(size.max(1)) {
        compositions(batch, page, templates, met, writer, report).await?;
    }
    drafts::leave_out(settings.deletions, &below.alone, writer, report).await
}

/// What a run met among the rows of its composition query.
#[derive(Debug, Default)]
struct Met {
    /// The versioned compositions the query answered.
    seen: BTreeSet<String>,
    /// The versions it answered that are drafts.
    drafts: Vec<ObjectVersionId>,
}

/// Reads up to `size` rows of `stream` into `page`, counting each as read,
/// and returns whether the stream ended and the refusal that ended it.
///
/// The rows read before a refused page are kept, so they are committed as
/// they were when each row was read alone.
async fn fill(
    stream: &mut (impl futures_util::Stream<Item = Result<Vec<serde_json::Value>, KeysetError>> + Unpin),
    page: &mut Vec<Vec<serde_json::Value>>,
    size: usize,
    report: &mut RunReport,
) -> (bool, Option<RunError>) {
    page.clear();
    while page.len() < size {
        match stream.next().await {
            Some(Ok(row)) => {
                report.compositions.read = report.compositions.read.saturating_add(1);
                page.push(row);
            }
            Some(Err(error)) => return (true, Some(RunError::Compositions(Box::new(error)))),
            None => return (true, None),
        }
    }
    (false, None)
}

/// Commits the compositions of one page of rows, reading the watermarks of
/// the whole page in one query when the run resumes.
async fn compositions<M: Mapper>(
    batch: &Batch<'_, M>,
    page: &[Vec<serde_json::Value>],
    templates: &mut Templates,
    met: &mut Met,
    writer: &mut CdmWriter,
    report: &mut RunReport,
) -> Result<(), RunError> {
    let sources: Vec<Result<Source, Refusal>> =
        page.iter().map(|row| source(batch.query, row)).collect();
    // NOTE: no specification governs this: our own design; a composition this
    // page commits is remembered, so a later row of it is skipped as before.
    let mut committed: BTreeMap<String, ObjectVersionId> = if batch.resume {
        let ids: Vec<&HierObjectId> = sources
            .iter()
            .filter_map(|source| source.as_ref().ok())
            .map(Source::versioned_object_uid)
            .collect();
        writer
            .watermarks(&ids)
            .await
            .map_err(RunError::Database)?
            .into_iter()
            .map(|(id, watermark)| (id, watermark.version_uid().clone()))
            .collect()
    } else {
        BTreeMap::new()
    };
    for (row, source) in page.iter().zip(sources) {
        let source = match source {
            Ok(source) => source,
            Err(refusal) => {
                report.composition_refused(None, &refusal);
                continue;
            }
        };
        let id = source.versioned_object_uid().value();
        met.seen.insert(id.to_owned());
        if batch
            .retry
            .is_some_and(|retry| !retry.compositions.contains(id))
        {
            report.compositions.skipped = report.compositions.skipped.saturating_add(1);
            continue;
        }
        let draft = drafts::draft_of(batch.query, row)
            .map_err(|error| RunError::Drafts(Box::new(error)))?;
        if let Some(draft) = draft {
            met.drafts.push(draft);
            continue;
        }
        if batch.resume && committed.get(id) == Some(source.version_uid()) {
            report.taken.insert(id.to_owned());
            report.compositions.skipped = report.compositions.skipped.saturating_add(1);
            continue;
        }
        let value = match cell(batch.query, row, "composition") {
            Ok(value) => value.clone(),
            Err(refusal) => {
                report.composition_refused(Some(&source), &refusal);
                continue;
            }
        };
        let read = Read {
            source: &source,
            context: batch.context.clone(),
            windows: batch.windows,
        };
        let refused = commit_one(&batch.step, templates, &read, value, writer, report).await?;
        if batch.resume && refused.is_none() {
            committed.insert(id.to_owned(), source.version_uid().clone());
        }
    }
    Ok(())
}

/// The visits a run derived.
#[derive(Debug)]
pub(crate) struct Visited {
    /// Their windows, for tying compositions.
    pub(crate) windows: Windows,
    /// The key of every visit the visit query answered, or nothing when it
    /// refused a row, since a refused row may belong to a visit it answered.
    pub(crate) answered: Option<Vec<VisitKey>>,
}

/// Reads the visit query for `scope`, when configured, and writes the visits
/// it derives.
///
/// Under [`VisitScope::Ehrs`] the query is narrowed to those EHRs
/// ([`CheckedQuery::narrowed`]); an empty list reads nothing and answers no
/// visit.
pub(crate) async fn read_visits(
    settings: &EtlSettings,
    cdr: &CdrClient,
    writer: &mut CdmWriter,
    report: &mut RunReport,
    scope: VisitScope<'_>,
) -> Result<Option<Visited>, RunError> {
    let Some(visits) = settings.visits.as_ref() else {
        return Ok(None);
    };
    let narrowed = match scope {
        VisitScope::All => None,
        VisitScope::Ehrs(ehrs) => {
            match visits
                .query
                .narrowed(ehrs)
                .map_err(|error| RunError::Narrowed(Box::new(error)))?
            {
                Some(narrowed) => Some(narrowed),
                None => {
                    return Ok(Some(Visited {
                        windows: Windows::default(),
                        answered: Some(Vec::new()),
                    }));
                }
            }
        }
    };
    let (query, parameters) = match narrowed.as_ref() {
        Some(narrowed) => (&narrowed.query, narrowed.parameters.clone()),
        None => (&visits.query, BTreeMap::new()),
    };
    // NOTE: no specification governs this: our own design; the visit query is never
    // bound to `--since`, so its answer holds every visit of its scope.
    let answered = rows(cdr, query, parameters.clone(), settings.page_size)
        .await
        .map_err(RunError::Visits)?;
    if visits.query.trusts_filled_starts() {
        report.warnings.push(String::from(visits::FILLED_STARTS));
    }
    let mut rows = Vec::with_capacity(answered.len());
    let mut unfinished = Vec::new();
    for row in answered {
        match drafts::draft_of(query, &row).map_err(|error| RunError::Drafts(Box::new(error)))? {
            Some(draft) => unfinished.push(draft),
            None => rows.push(row),
        }
    }
    let below = drafts::below(cdr, query, unfinished, &parameters, settings.page_size)
        .await
        .map_err(|error| RunError::Drafts(Box::new(error)))?;
    rows.extend(below.rows);
    let grouped = visits::group(query, &rows, &settings.time_zone);
    for refusal in &grouped.refusals {
        report.refusal(None, refusal);
    }
    report.derived.visit_occurrence = writer
        .write_visits(&grouped.visits, visits.concepts)
        .await
        .map_err(RunError::Database)?;
    let answered = grouped.refusals.is_empty().then(|| {
        grouped
            .visits
            .iter()
            .map(|visit| visit.key().clone())
            .collect()
    });
    Ok(Some(Visited {
        windows: Windows::new(&grouped.visits),
        answered,
    }))
}

/// Retires the visits the visit query no longer answers, then rebuilds the
/// derived tables whole, after every commit and removal of the run, and
/// counts the `PERSON` rows.
pub(crate) async fn derive(
    settings: &EtlSettings,
    writer: &mut CdmWriter,
    report: &mut RunReport,
    answered: Option<&[VisitKey]>,
) -> Result<(), RunError> {
    if let Some(answered) = answered {
        let retired = writer
            .retire_visits(answered, VisitScope::All)
            .await
            .map_err(RunError::Database)?;
        report.derived.visit_occurrence_removed = retired.removed;
        report.derived.visit_occurrence_referenced = retired.referenced;
    }
    report.derived.observation_period = derived::observation_period(
        writer,
        settings.observation_period_type_concept_id,
        settings.derived_tables,
    )
    .await
    .map_err(RunError::Database)?;
    report.derived.condition_era =
        derived::era(writer, derived::Era::Condition, settings.derived_tables)
            .await
            .map_err(RunError::Database)?;
    report.derived.drug_era = derived::era(writer, derived::Era::Drug, settings.derived_tables)
        .await
        .map_err(RunError::Database)?;
    let persons = writer.persons().await.map_err(RunError::Database)?;
    report.persons = Persons {
        total: persons.total,
        placeholders: persons.placeholders,
    };
    Ok(())
}

/// One composition version and what the run knows when it maps it.
pub(crate) struct Read<'r> {
    /// The composition version.
    pub(crate) source: &'r Source,
    /// The configured context.
    pub(crate) context: MappingContext,
    /// The derived visits, when the run derives them.
    pub(crate) windows: Option<&'r Windows>,
}

/// What one commit reads through and writes under.
pub(crate) struct Step<'s, M> {
    /// The CDR the templates come from.
    pub(crate) cdr: &'s CdrClient,
    /// The mapper.
    pub(crate) mapper: &'s M,
    /// The run the watermark names.
    pub(crate) run_id: &'s RunId,
}

/// Validates, maps and commits the canonical composition `value` of the
/// version `read` names, recording the outcome in `report`; answers the
/// refusal of a composition the mapper or the writer refused.
///
/// The batch run and the incremental load (`crate::etl::incremental`) commit
/// each composition through this one step.
///
/// # Errors
///
/// Returns [`RunError::Template`] when the CDR does not answer a template
/// fetch and [`RunError::Database`] when the writer's connection closed.
pub(crate) async fn commit_one<M: Mapper>(
    step: &Step<'_, M>,
    templates: &mut Templates,
    read: &Read<'_>,
    value: serde_json::Value,
    writer: &mut CdmWriter,
    report: &mut RunReport,
) -> Result<Option<Refusal>, RunError> {
    let (graph, tie) = match composition(step.cdr, templates, read, value, step.mapper).await? {
        Ok(outcome) => outcome,
        Err(refusal) => {
            report.composition_refused(Some(read.source), &refusal);
            return Ok(Some(refusal));
        }
    };
    match writer.commit(&graph, step.run_id, None).await {
        Ok(written) => {
            report.committed(read.source, &written);
            report.tied(tie.as_ref());
            Ok(None)
        }
        Err(error) if writer.is_closed() => Err(RunError::Database(error)),
        Err(error) => {
            if matches!(error, WriteError::UnknownPerson { .. }) {
                report.without_person = report.without_person.saturating_add(1);
            }
            let refusal = Refusal::new(ferrohealth_server::run::chain(&error));
            report.engine_outcomes(Some(read.source), graph.report());
            report.composition_refused(Some(read.source), &refusal);
            Ok(Some(refusal))
        }
    }
}

/// Validates and maps the canonical composition `value`, tied to its visit
/// when the run derives visits.
async fn composition<M: Mapper>(
    cdr: &CdrClient,
    templates: &mut Templates,
    read: &Read<'_>,
    value: serde_json::Value,
    mapper: &M,
) -> Result<Result<(RecordGraph, Option<Tie>), Refusal>, RunError> {
    if !value.is_object() {
        return Ok(Err(Refusal::new(
            "the composition row's `composition` is no canonical JSON object",
        )));
    }
    let index = match template_of(cdr, templates, &value).await? {
        Ok(index) => index,
        Err(refusal) => return Ok(Err(refusal)),
    };
    let canonical = match index.accept(value) {
        Ok(canonical) => canonical,
        Err(error) => return Ok(Err(Refusal::new(ferrohealth_server::run::chain(&error)))),
    };
    let Some(windows) = read.windows else {
        return Ok(map(mapper, read, &canonical, &index, None)
            .await
            .map(|graph| (graph, None)));
    };
    Ok(tied(mapper, read, &canonical, &index, windows).await)
}

/// Maps `canonical` tied to the visit its moment falls in.
async fn tied<M: Mapper>(
    mapper: &M,
    read: &Read<'_>,
    canonical: &CanonicalComposition,
    index: &WebTemplateIndex,
    windows: &Windows,
) -> Result<(RecordGraph, Option<Tie>), Refusal> {
    let anchor = tie::anchor(canonical, &read.context.zone)?;
    let ehr = read.source.ehr_id();
    let facility = anchor.facility.as_deref();
    if let Some(moment) = anchor.moment {
        let tie = windows.tie(ehr, moment, facility);
        let graph = map(mapper, read, canonical, index, tie.visit()).await?;
        return Ok((graph, Some(tie)));
    }
    // NOTE: no specification governs this: our own design; a composition with no
    // context start time is tied by the first date its mapping resolved.
    let graph = map(mapper, read, canonical, index, None).await?;
    let tie = tie::resolved_moment(&graph)
        .map_or(Tie::Outside, |moment| windows.tie(ehr, moment, facility));
    let graph = match tie.visit() {
        Some(visit) => map(mapper, read, canonical, index, Some(visit)).await?,
        None => graph,
    };
    Ok((graph, Some(tie)))
}

/// Maps `canonical` with `visit`, checking that the graph names the
/// composition.
async fn map<M: Mapper>(
    mapper: &M,
    read: &Read<'_>,
    canonical: &CanonicalComposition,
    index: &WebTemplateIndex,
    visit: Option<&VisitKey>,
) -> Result<RecordGraph, Refusal> {
    let graph = mapper
        .map(&SourceComposition {
            source: read.source.clone(),
            composition: canonical,
            template: index,
            visit,
            context: read.context.clone(),
        })
        .await?;
    if graph.source() == read.source {
        Ok(graph)
    } else {
        Err(Refusal::new(
            "the mapper answered with the graph of another composition",
        ))
    }
}

/// Returns the zone of `settings` when the database's rows are written in it
/// or it holds none.
///
/// # Errors
///
/// Returns [`RunError::TimeZone`] when an earlier load wrote in another zone,
/// and [`RunError::Database`] when the side table cannot be read.
pub(crate) async fn one_zone<'a>(
    settings: &'a EtlSettings,
    writer: &CdmWriter,
) -> Result<&'a jiff::tz::TimeZone, RunError> {
    let configured = settings.time_zone.iana_name().unwrap_or_default();
    // NOTE: HL7 FHIR to OMOP 2.0.0 §f2o-072; one zone "applied consistently across the instance".
    let held = writer.time_zones().await.map_err(RunError::Database)?;
    match held.into_iter().find(|held| held != configured) {
        None => Ok(&settings.time_zone),
        Some(held) => Err(RunError::TimeZone {
            held,
            configured: configured.to_owned(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::source;
    use crate::aql::{CheckedQuery, Query};
    use serde_json::json;

    /// The version every case reads.
    const VERSION: &str = "8849182c-82ad-4088-a07f-48ead4180515::ferrobridge.test::2";

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn the_versioned_object_is_read_from_the_version_when_the_query_selects_none() {
        let query = CheckedQuery::new(Query::Compositions,
            "SELECT e/ehr_id/value AS ehr_id, v/uid/value AS version_uid, c AS composition \
             FROM EHR e CONTAINS VERSION v[LATEST_VERSION] CONTAINS COMPOSITION c ORDER BY v/uid/value",
        )
        .expect("the query checks");
        let read =
            source(&query, &[json!("ehr-1"), json!(VERSION), json!({})]).expect("the row reads");
        assert_eq!(
            "8849182c-82ad-4088-a07f-48ead4180515",
            read.versioned_object_uid().value()
        );
    }

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn a_selected_versioned_object_of_another_version_is_refused() {
        let query = CheckedQuery::new(Query::Compositions,
            "SELECT e/ehr_id/value AS ehr_id, vo/uid/value AS versioned_object_uid, \
             v/uid/value AS version_uid, c AS composition \
             FROM EHR e CONTAINS VERSIONED_OBJECT vo CONTAINS VERSION v[LATEST_VERSION] CONTAINS COMPOSITION c \
             ORDER BY v/uid/value",
        )
        .expect("the query checks");
        let row = [json!("ehr-1"), json!("another"), json!(VERSION), json!({})];
        assert!(
            source(&query, &row).is_err(),
            "the version is no version of it"
        );
    }
}
