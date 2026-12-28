// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whose results an order number leads to.
//!
//! A sender's order number can name a report in the record of another patient,
//! as when a result was sent under the wrong number first. Only a report of the
//! message's own patient takes in a result, and after a merge one in either of
//! their records does. No specification governs this: our own design.

use fhir_types::codec::Value;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;

use super::bundle::of_kind;
use super::refusal::{Unsettled, Why};
use super::sent::Sent;
use crate::cdr::ids::EhrId;
use crate::facade::Facade;
use crate::facade::ingest::Ingest;
use crate::facade::ingest::whose::Touch;
use crate::hl7v2::exchange::Run;
use crate::identity::FhirResourceId;
use crate::identity::placed::Digest;
use crate::identity::result::Report;

/// The EHRs of the message's patient, asked once.
#[derive(Debug)]
pub(super) enum Patient {
    /// Nobody asked yet; the message is delivered or tried.
    Unasked(Run),
    /// The patient has these: more than one when another person was merged into
    /// them, and none when they have no record.
    Has(Vec<EhrId>),
}

impl Patient {
    /// Returns the EHRs of the patient `bundle` names.
    async fn ehrs(&mut self, ingest: &Ingest<'_>, bundle: &Value) -> Result<&[EhrId], Unsettled> {
        if let Self::Unasked(run) = *self {
            let patients = of_kind(bundle, "Patient");
            let found = match (patients.first(), run) {
                (Some((_, _, patient)), Run::Delivery) => ingest.ehrs_of_patient(patient).await,
                (Some((_, _, patient)), Run::Trial) => ingest.known_ehrs(patient).await,
                (None, _) => Ok(Vec::new()),
            };
            *self = Self::Has(found.map_err(Unsettled::Upstream)?);
        }
        Ok(match self {
            Self::Has(ehrs) => ehrs,
            Self::Unasked(_) => &[],
        })
    }

    /// Takes the reports that stand in the record of another patient than
    /// `bundle` names out of `known`, and returns each with its container. One
    /// the map does not place stays.
    pub(super) async fn others(
        &mut self,
        facade: &Facade,
        (ingest, bundle): (&Ingest<'_>, &Value),
        known: &mut Vec<Report>,
    ) -> Result<Vec<(Report, HierObjectId)>, Unsettled> {
        let (mut own, mut others) = (Vec::new(), Vec::new());
        for report in known.drain(..) {
            // NOTE: a report without a place legitimately stays: what changes it finds it gone.
            let Ok(id) = FhirResourceId::new(&report.id) else {
                own.push(report);
                continue;
            };
            let Some(binding) = facade.store().binding_of(&report.kind, &id).await? else {
                own.push(report);
                continue;
            };
            if self
                .ehrs(ingest, bundle)
                .await?
                .contains(&binding.ehr(&id)?)
            {
                own.push(report);
            } else {
                others.push((report, binding.container(&id)?));
            }
        }
        *known = own;
        Ok(others)
    }
}

/// Refuses a change of the composition `container`, which stands in the record of
/// another person than the patient of `bundle`, while a person decides about it, and
/// already before it is listed for one: it came in under the number of this patient.
///
/// # Errors
///
/// Returns that refusal, and those of a store or an identity source that does not
/// answer.
pub(super) async fn awaits(
    ingest: &Ingest<'_>,
    bundle: &Value,
    container: &HierObjectId,
) -> Result<(), Unsettled> {
    ingest
        .decided(container)
        .await
        .map_err(Unsettled::Upstream)?;
    let patients = of_kind(bundle, "Patient");
    let Some((_, _, patient)) = patients.first() else {
        return Ok(());
    };
    ingest
        .came_under_another(patient, container)
        .await
        .map_err(Unsettled::Upstream)
}

/// Refuses to do `what` to the composition `container`, which stands in the record of the
/// patient of `bundle` and may be of another person since a merge was undone.
///
/// # Errors
///
/// Returns that refusal, and those of a store or an identity source that does not
/// answer.
pub(super) async fn is_its_own(
    (ingest, bundle): (&Ingest<'_>, &Value),
    (container, what): (&HierObjectId, Touch),
) -> Result<(), Unsettled> {
    let listed = match what {
        Touch::Change => ingest.changeable(container).await,
        Touch::Withdrawal => ingest.decided(container).await,
    };
    listed.map_err(Unsettled::Upstream)?;
    let patients = of_kind(bundle, "Patient");
    let Some((_, _, patient)) = patients.first() else {
        return Ok(());
    };
    let judged = ingest.is_of_the_patient(patient, (container, what)).await;
    judged.map_err(Unsettled::Upstream)
}

/// Judges the result `one` of the ordered `test`, which no report of its own
/// patient holds, against those of `others`.
///
/// # Errors
///
/// Returns the refusal of a result one of them holds, when a person has to
/// decide first in whose record that one belongs, and when `one` corrects it.
pub(super) async fn of_nobody_else(
    (ingest, bundle): (&Ingest<'_>, &Value),
    others: &[(Report, HierObjectId)],
    (test, one): (&Digest, &Sent<'_>),
) -> Result<(), Unsettled> {
    let what = &one.unit.said.what;
    let mut held = others.iter().filter(|(report, _)| {
        report.test == *test && report.results.iter().any(|stored| stored.what == *what)
    });
    for (_, container) in held.clone() {
        awaits(ingest, bundle, container).await?;
    }
    if one.corrects() && held.next().is_some() {
        return Err(one.refused(Why::OtherPatient));
    }
    Ok(())
}
