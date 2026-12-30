// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The commit of one composition: validated, mapped, tied to its visit and written,
//! or refused.
//!
//! No specification governs the order of a load: our own design.

use omop_cdm::graph::{
    RecordGraph,
    key::{Source, VisitKey},
    report::{Refusal, Report},
};
use omop_cdm::writer::{CdmWriter, error::WriteError, input::RunId};
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_mapping_core::template::PathError;

use super::report::RunReport;
use super::tie::{self, Tie, Windows};
use super::visited::Visited;
use super::{Mapper, MappingContext, RunError, SourceComposition, Templates, template_of};
use crate::cdr::CdrClient;

/// One composition version and what the run knows when it maps it.
pub(crate) struct Read<'r> {
    /// The composition version.
    pub(crate) source: &'r Source,
    /// The configured context.
    pub(crate) context: MappingContext,
}

/// What became of one composition.
#[derive(Debug)]
pub(crate) enum Outcome {
    /// Its rows are written.
    Committed,
    /// It was refused, which the report says.
    Refused(Refusal),
    /// Its person has no `PERSON` row, which the report does not say yet: a later
    /// composition may write that row. What its mapping counted stands beside it.
    WithoutPerson(Refusal, Box<Report>),
}

/// Why one attempt to write a composition wrote nothing.
enum Failed {
    /// It was not mapped.
    Unmapped(Refusal),
    /// The writer refused what the mapping made, which counted this.
    Unwritten(Refusal, Box<Report>),
    /// Its person has no `PERSON` row.
    WithoutPerson(Refusal, Box<Report>),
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
/// version `read` names, recording the outcome in `report`.
///
/// Where the visits of its EHR wait for their person, it is committed without a
/// visit first, since it may write the `PERSON` row, and again once they stand.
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
    (read, mut visited): (&Read<'_>, Option<&mut Visited>),
    value: serde_json::Value,
    writer: &mut CdmWriter,
    report: &mut RunReport,
) -> Result<Outcome, RunError> {
    let ehr = read.source.ehr_id().value();
    if let Some(visited) = visited.as_deref_mut()
        && visited.waiting.contains_key(ehr)
    {
        let first = attempt(step, templates, (read, None), value.clone(), writer).await?;
        if let Err(failed) = first {
            return Ok(refused(failed, read.source, report));
        }
        visited.arrived(ehr, writer, report).await?;
    }
    let windows = visited.map(|visited| &visited.windows);
    Ok(
        match attempt(step, templates, (read, windows), value, writer).await? {
            Ok((written, tie)) => {
                report.committed(read.source, &written);
                report.tied(tie.as_ref());
                Outcome::Committed
            }
            Err(failed) => refused(failed, read.source, report),
        },
    )
}

/// Returns what became of the composition `source` that `failed`, once `report` says
/// it, where that is final.
fn refused(failed: Failed, source: &Source, report: &mut RunReport) -> Outcome {
    let refusal = match failed {
        Failed::WithoutPerson(refusal, counted) => {
            return Outcome::WithoutPerson(refusal, counted);
        }
        Failed::Unwritten(refusal, counted) => {
            report.engine_outcomes(Some(source), &counted);
            refusal
        }
        Failed::Unmapped(refusal) => refusal,
    };
    report.composition_refused(Some(source), &refusal);
    Outcome::Refused(refusal)
}

/// Maps the composition `value` of the version `read` names, tied to its visit among
/// `windows`, and writes its rows. The report hears of it from the caller.
async fn attempt<M: Mapper>(
    step: &Step<'_, M>,
    templates: &mut Templates,
    (read, windows): (&Read<'_>, Option<&Windows>),
    value: serde_json::Value,
    writer: &mut CdmWriter,
) -> Result<Result<(Report, Option<Tie>), Failed>, RunError> {
    let mapped = composition(step.cdr, templates, (read, windows), value, step.mapper).await?;
    let (graph, tie) = match mapped {
        Ok(mapped) => mapped,
        Err(refusal) => return Ok(Err(Failed::Unmapped(refusal))),
    };
    match writer.commit(&graph, step.run_id, None).await {
        Ok(written) => Ok(Ok((written, tie))),
        Err(error) if writer.is_closed() => Err(RunError::Database(error)),
        Err(error) => {
            let refusal = Refusal::new(ferrohealth_server::run::chain(&error));
            let counted = Box::new(graph.report().clone());
            Ok(Err(if matches!(error, WriteError::UnknownPerson { .. }) {
                Failed::WithoutPerson(refusal, counted)
            } else {
                Failed::Unwritten(refusal, counted)
            }))
        }
    }
}

/// Validates and maps the canonical composition `value`, tied to its visit
/// when the run derives visits.
async fn composition<M: Mapper>(
    cdr: &CdrClient,
    templates: &mut Templates,
    (read, windows): (&Read<'_>, Option<&Windows>),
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
        Err(error) => return Ok(Err(Refusal::new(unaccepted(&error)))),
    };
    let Some(windows) = windows else {
        return Ok(map(mapper, read, &canonical, &index, None)
            .await
            .map(|graph| (graph, None)));
    };
    Ok(tied(mapper, read, &canonical, &index, windows).await)
}

/// Returns the text of the refusal of a composition its template does not
/// accept, by the path and the kind of each finding.
///
/// The validator's own messages quote the value they refuse, and a refusal
/// goes to the run report, the failures queue and the log.
pub(super) fn unaccepted(error: &PathError) -> String {
    match error {
        PathError::InvalidComposition {
            template_id,
            places,
            ..
        } => format!(
            "the composition does not validate against `{template_id}`: {}",
            places.join("; ")
        ),
        other => ferrohealth_server::run::chain(other),
    }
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

#[cfg(test)]
mod tests {
    use super::{PathError, unaccepted};

    #[test]
    fn the_refusal_of_an_invalid_composition_quotes_no_value() {
        let refused = PathError::InvalidComposition {
            template_id: "invented.v1".to_owned(),
            messages: vec!["/content: magnitude 312 is outside the constrained range".to_owned()],
            places: vec!["/content: a number is outside its range".to_owned()],
            missing: Vec::new(),
        };
        assert_eq!(
            unaccepted(&refused),
            "the composition does not validate against `invented.v1`: \
             /content: a number is outside its range"
        );
    }
}
