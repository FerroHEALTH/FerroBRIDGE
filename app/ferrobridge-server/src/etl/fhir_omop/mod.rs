// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `etl fhir`: FHIR R4 resources into the OMOP CDM through the R4 maps of the
//! HL7 FHIR to OMOP guide 2.0.0 on the FHIR Mapping Language engine, with no
//! CDR (`docs/architecture.md` §5.6).
//!
//! Patients commit first and Encounters next, so the rows of the other
//! resources find the PERSON and the visit they name ([`rows`]).
//! Each resource runs through the maps of its type ([`guide`]), each
//! `translate` is answered from the OHDSI vocabulary, and the rows it writes
//! are committed through the CDM writer, one resource per transaction
//! ([`rows`]). A resource no map reads, or for which no map writes a row, is
//! counted by its type in the report; a resource a map or the writer refuses
//! is reported with the reason.

#![expect(
    clippy::disallowed_types,
    reason = "the resources are read as the JSON the input holds"
)]

pub mod guide;
pub mod input;
pub mod keys;
pub mod rows;

use std::collections::BTreeMap;

use omocl::engine::concept::ConceptSource;
use omop_cdm::graph::key::Source;
use omop_cdm::graph::report::Refusal;
use omop_cdm::writer::CdmWriter;
use omop_cdm::writer::input::RunId;
use omop_cdm::writer::origin::ResourceOrigin;
use serde::Serialize;
use serde_json::Value;

use crate::config::EtlSettings;
use crate::etl::RunError;
use crate::etl::report::RunReport;

/// The resources a run read, and what each came to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Resources {
    /// The resources read from the input.
    pub read: u64,
    /// The resources whose rows the writer committed.
    pub written: u64,
    /// The resources a map or the writer refused, or that carry no id or no
    /// subject.
    pub refused: u64,
    /// The resources no map of the guide wrote a row for, counted by type.
    pub unmapped: BTreeMap<String, u64>,
}

impl std::fmt::Display for Resources {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let unmapped: u64 = self.unmapped.values().sum();
        write!(
            f,
            "resources: {} read, {} written, {} refused, {unmapped} unmapped",
            self.read, self.written, self.refused
        )?;
        for (kind, count) in &self.unmapped {
            write!(f, "; {count} {kind}")?;
        }
        Ok(())
    }
}

/// Runs `resources` through `guide` into the CDM through `writer`, answering
/// each `translate` from `concepts`, and returns the run's report.
///
/// A resource the guide maps no row for and one a map or the writer refuses
/// are each counted in the report and the run goes on; the visit derivation
/// needs a CDR, so the run derives no visit.
///
/// # Errors
///
/// Returns [`RunError::Database`] when the CDM database stops the run.
pub async fn run<C: ConceptSource>(
    resources: &[Value],
    guide: &guide::Guide,
    concepts: &C,
    settings: &EtlSettings,
    writer: &mut CdmWriter,
    run_id: &RunId,
) -> Result<RunReport, RunError> {
    let mut report = RunReport::new(run_id.as_str());
    let mut counts = Resources::default();
    // NOTE: no specification governs this: our own design; a row names a PERSON or a visit
    // another resource's map writes, so Patients commit first, then Encounters.
    let mut ordered: Vec<&Value> = resources.iter().collect();
    ordered.sort_by_key(|resource| match input::resource_type(resource) {
        Some("Patient") => 0,
        Some("Encounter") => 1,
        _ => 2,
    });
    for resource in ordered {
        counts.read = counts.read.saturating_add(1);
        let kind = input::resource_type(resource).unwrap_or_default();
        let unmapped = |counts: &mut Resources| {
            let count = counts.unmapped.entry(kind.to_owned()).or_default();
            *count = count.saturating_add(1);
        };
        if guide.routes(kind).is_empty() {
            unmapped(&mut counts);
            continue;
        }
        let source = match keys::source_of(resource, kind) {
            Ok(source) => source,
            Err(reason) => {
                refused(&mut report, &mut counts, None, &reason);
                continue;
            }
        };
        let graph = match rows::graph(guide, concepts, resource, kind, &source).await {
            Ok(graph) => graph,
            Err(reason) => {
                refused(&mut report, &mut counts, Some(&source), &reason);
                continue;
            }
        };
        if graph.rows().is_empty() {
            unmapped(&mut counts);
            continue;
        }
        report.compositions.read = report.compositions.read.saturating_add(1);
        let origin = ResourceOrigin {
            resource_type: kind.to_owned(),
            id: resource
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            version: resource
                .pointer("/meta/versionId")
                .and_then(Value::as_str)
                .map(str::to_owned),
        };
        match writer.commit(&graph, run_id, Some(&origin)).await {
            Ok(written) => {
                counts.written = counts.written.saturating_add(1);
                report.committed(&source, &written);
            }
            Err(error) if writer.is_closed() => return Err(RunError::Database(error)),
            Err(error) => {
                report.engine_outcomes(Some(&source), graph.report());
                let reason = ferrohealth_server::run::chain(&error);
                refused(&mut report, &mut counts, Some(&source), &reason);
            }
        }
    }
    report.resources = Some(counts);
    crate::etl::derive(settings, writer, &mut report, None).await?;
    Ok(report)
}

/// Counts the resource `source` names as refused for `reason`.
fn refused(report: &mut RunReport, counts: &mut Resources, source: Option<&Source>, reason: &str) {
    counts.refused = counts.refused.saturating_add(1);
    report.composition_refused(source, &Refusal::new(reason));
}
