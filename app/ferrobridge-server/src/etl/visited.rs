// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The visits a run derived, and those that wait for the `PERSON` row of their
//! person, which a later composition of the run may write.
//!
//! No specification governs the order of a load: our own design.

use std::collections::{BTreeMap, BTreeSet};

use omop_cdm::graph::key::{Visit, VisitKey};
use omop_cdm::writer::{CdmWriter, input::VisitConcepts, removal::VisitScope};

use super::report::RunReport;
use super::tie::Windows;
use super::{RunError, drafts, rows, visits};
use crate::cdr::CdrClient;
use crate::config::EtlSettings;

/// The visits a run derived.
#[derive(Debug)]
pub(crate) struct Visited {
    /// The windows of those that are written, for tying compositions.
    pub(super) windows: Windows,
    /// Those that wait for the `PERSON` row of their person, by EHR.
    pub(super) waiting: BTreeMap<String, Vec<Visit>>,
    /// The concepts each is written with.
    concepts: VisitConcepts,
    /// The key of every visit the visit query answered, or nothing when it
    /// refused a row, since a refused row may belong to a visit it answered.
    pub(crate) answered: Option<Vec<VisitKey>>,
}

impl Visited {
    /// Writes `visits` and returns those that are written, each open to its
    /// compositions, and those that wait for their person, with how many rows were
    /// written.
    async fn write(
        visits: Vec<Visit>,
        concepts: VisitConcepts,
        writer: &mut CdmWriter,
    ) -> Result<(Self, u64), RunError> {
        let written = writer
            .write_visits(&visits, concepts)
            .await
            .map_err(RunError::Database)?;
        let without: BTreeSet<VisitKey> = written.without_person.into_iter().collect();
        let (late, standing): (Vec<Visit>, Vec<Visit>) = visits
            .into_iter()
            .partition(|visit| without.contains(visit.key()));
        let mut waiting: BTreeMap<String, Vec<Visit>> = BTreeMap::new();
        for visit in late {
            let ehr = visit.key().ehr_id().value().to_owned();
            waiting.entry(ehr).or_default().push(visit);
        }
        let visited = Self {
            windows: Windows::new(&standing),
            waiting,
            concepts,
            answered: None,
        };
        Ok((visited, written.rows))
    }

    /// Replaces what is known of the visits of each of `ehrs` with what `read` holds.
    pub(crate) fn replace(&mut self, ehrs: &[&str], read: Self) {
        for ehr in ehrs {
            self.waiting.remove(*ehr);
        }
        self.waiting.extend(read.waiting);
        self.windows.replace(ehrs, read.windows);
    }

    /// Writes the visits of `ehr` that waited for the `PERSON` row of their person.
    pub(super) async fn arrived(
        &mut self,
        ehr: &str,
        writer: &mut CdmWriter,
        report: &mut RunReport,
    ) -> Result<(), RunError> {
        let Some(visits) = self.waiting.remove(ehr) else {
            return Ok(());
        };
        let (read, rows) = Self::write(visits, self.concepts, writer).await?;
        report.derived.visit_occurrence = report.derived.visit_occurrence.saturating_add(rows);
        self.replace(&[ehr], read);
        Ok(())
    }
}

/// Reads the visit query for `scope`, when configured, and writes the visits
/// it derives.
///
/// Under [`VisitScope::Ehrs`] the query is narrowed to those EHRs
/// ([`narrowed`](crate::aql::CheckedQuery::narrowed)); an empty list reads nothing and answers no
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
                        waiting: BTreeMap::new(),
                        concepts: visits.concepts,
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
    let answered = grouped.refusals.is_empty().then(|| {
        grouped
            .visits
            .iter()
            .map(|visit| visit.key().clone())
            .collect()
    });
    let (visited, rows) = Visited::write(grouped.visits, visits.concepts, writer).await?;
    report.derived.visit_occurrence = rows;
    Ok(Some(Visited {
        answered,
        ..visited
    }))
}
