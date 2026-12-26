// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a laboratory takes back (OBX-11 `D` and `W`, HL7 table 0085).
//!
//! A result that is taken back leaves the report it stands in. When it was the
//! last one, the composition is deleted, and the versions before stay readable.
//! What was taken back is remembered, so an older message that comes again does
//! not bring it back. No specification governs that: our own design.

use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;

use super::bundle::Entry;
use super::changes::Planned;
use super::matching::{about, why};
use super::plan::{Plan, Said, decide};
use super::refusal::{Unsettled, Why};
use super::sent::Sent;
use crate::cdr::ids::EhrId;
use crate::facade::ingest::Ingest;
use crate::identity::FhirResourceId;
use crate::identity::hands::Hands;
use crate::identity::record::CompositionBinding;
use crate::identity::result::{Finality, Frame, Mark, Report, ResultRecord, Stored};
use crate::identity::store::StoreError;
use fhir_types::codec::Value;

/// The status of a report a result was taken out of (FHIR R4,
/// `DiagnosticReportStatus`).
pub(super) const CORRECTED: &str = "corrected";

/// A composition none of whose results stands any more.
#[derive(Debug, Clone, PartialEq)]
pub struct Emptied {
    /// The EHR it is in.
    pub ehr_id: EhrId,
    /// Its version container.
    pub container: HierObjectId,
    /// Its template.
    pub template_id: String,
    /// The version that was checked to be of the bridge alone, `None` for one
    /// that is deleted already. No later one is deleted.
    pub checked: Option<ObjectVersionId>,
    /// The place of the first result that empties it among the OBX segments.
    pub sequence: usize,
}

impl Emptied {
    /// Returns the composition the resource `id` is bound to by `binding`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] for a binding that names no legal EHR or version
    /// container.
    pub(super) fn of(
        binding: &CompositionBinding,
        id: &FhirResourceId,
        sequence: usize,
    ) -> Result<Self, StoreError> {
        Ok(Self {
            ehr_id: binding.ehr(id)?,
            container: binding.container(id)?,
            template_id: binding.template_id.clone(),
            checked: None,
            sequence,
        })
    }

    /// Checks whether the bridge alone wrote the composition, `hands` being what
    /// it remembers of its versions, and keeps the version that was checked. One that is deleted already has nothing to lose.
    ///
    /// # Errors
    ///
    /// Returns the refusal of the CDR when the composition cannot be read.
    pub(super) async fn is_of(
        &mut self,
        hands: &Hands,
        ingest: &Ingest<'_>,
    ) -> Result<bool, Unsettled> {
        match ingest.latest(&self.ehr_id, &self.container).await {
            Ok((version, _)) => {
                let sole = hands.sole_at(&version);
                self.checked = Some(version);
                Ok(sole)
            }
            Err(refused) if refused.status() == http::StatusCode::GONE => Ok(true),
            Err(refused) => Err(Unsettled::Upstream(refused)),
        }
    }
}

/// One result that is taken back, to be remembered once that is committed.
#[derive(Debug)]
pub(super) struct TakenBack {
    /// The place of its row.
    pub(super) row: usize,
    /// The type and the id of the resource its report is stored as.
    pub(super) report: (String, String),
    /// What the message says of it.
    pub(super) said: Said,
    /// The status the message gives its report when that says that it was
    /// corrected.
    pub(super) corrected: Option<String>,
}

impl TakenBack {
    /// Marks this result in `record` as taken back.
    pub(super) fn mark(self, record: &mut ResultRecord) {
        let (kind, id) = self.report;
        let report = record
            .reports
            .iter_mut()
            .find(|report| report.kind == kind && report.id == id);
        let stood = report.and_then(|report| {
            let status = self.corrected.or(report.frame.corrected.take());
            report.frame.corrected = status.or_else(|| Some(CORRECTED.to_owned()));
            report.results.iter_mut().find(|stored| {
                stored.what == self.said.what && stored.finality != Finality::Withdrawn
            })
        });
        if let Some(stood) = stood {
            *stood = Stored {
                what: self.said.what,
                value: None,
                content: self.said.content,
                mark: Mark {
                    device: stood.mark.device.take().or(self.said.mark.device),
                    read: self.said.mark.read,
                },
                finality: Finality::Withdrawn,
                corrected: None,
                at: self.said.at.or(stood.at),
                until: self.said.until,
                timed: stood.timed,
                nodes: Vec::new(),
            };
        }
    }
}

/// Whether a message whose results are `planned` changes nothing of a report
/// that is gone, none of whose results stands.
///
/// # Errors
///
/// Returns the refusal of new results beside one that was taken back, which the
/// maps would put in one report with it.
pub(super) fn stays_gone(planned: &[Planned<'_, '_>]) -> Result<bool, Unsettled> {
    let again = |(_, _, plan): &Planned<'_, '_>| matches!(plan, Some(Plan::Same | Plan::Older));
    if planned.iter().all(again) {
        return Ok(true);
    }
    planned
        .iter()
        .find(|one| one.0.takes_back() || again(one))
        .map_or(Ok(false), |(one, _, _)| {
            Err(one.refused(Why::BesideRepeated))
        })
}

/// Returns the refusal of the first of `sent`, of whose report the message says
/// `said`, that was taken back out of `report` and is not newer than that.
pub(super) fn late((report, said): (&Report, &Frame), sent: &[Sent<'_>]) -> Option<Unsettled> {
    sent.iter().find_map(|one| {
        let stored = about(report, said, one)?;
        if stored.finality != Finality::Withdrawn {
            return None;
        }
        match decide(stored, &one.unit.said) {
            Ok(Plan::Older) => Some(one.refused(Why::BesideRepeated)),
            Ok(_) => None,
            Err(refusal) => Some(one.refused(why(refusal))),
        }
    })
}

/// The results of `report` that were not taken back.
pub(super) fn standing(report: &Report) -> impl Iterator<Item = &Stored> {
    report
        .results
        .iter()
        .filter(|stored| stored.finality != Finality::Withdrawn)
}

/// The place of the one entry of `reports` that names the order `number`, `None`
/// when none or several do.
pub(super) fn report_numbered(reports: &[Entry<'_>], number: &str) -> Option<usize> {
    let named = |resource: &Value| {
        resource
            .get("identifier")
            .and_then(Value::as_array)
            .unwrap_or_default()
            .iter()
            .any(|identifier| identifier.get("value").and_then(Value::as_str) == Some(number))
    };
    let mut found = reports.iter().filter(|(_, _, resource)| named(resource));
    match (found.next(), found.next()) {
        (Some((place, _, _)), None) => Some(*place),
        _ => None,
    }
}
