// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whose record the results of a message stand in.

use fhir_types::codec::Value;

use super::bundle::of_kind;
use super::refusal::Unsettled;
use crate::cdr::ids::EhrId;
use crate::facade::ingest::Ingest;
use crate::hl7v2::exchange::Run;
use crate::identity::FhirResourceId;
use crate::identity::result::Report;
use crate::identity::store::Store;

/// The EHR of the message's patient, asked once.
#[derive(Debug)]
pub(super) enum Patient {
    /// Nobody asked yet; the message is delivered or tried.
    Unasked(Run),
    /// The patient has no record.
    Without,
    /// The patient has this one.
    With(EhrId),
}

impl Patient {
    /// Whether `ehr` is the EHR of the patient `bundle` names.
    async fn has(
        &mut self,
        ingest: &Ingest<'_>,
        bundle: &Value,
        ehr: &EhrId,
    ) -> Result<bool, Unsettled> {
        if let Self::Unasked(run) = *self {
            let patients = of_kind(bundle, "Patient");
            let found = match (patients.first(), run) {
                (Some((_, _, patient)), Run::Delivery) => ingest.ehr_of_patient(patient).await,
                (Some((_, _, patient)), Run::Trial) => ingest.known_ehr(patient).await,
                (None, _) => Ok(None),
            }
            .map_err(Unsettled::Upstream)?;
            *self = found.map_or(Self::Without, Self::With);
        }
        Ok(matches!(self, Self::With(found) if found == ehr))
    }

    /// Returns those of `reports` that are in the record of the patient `bundle`
    /// names, and those of other patients: one order number can be of both when
    /// a result was sent for the wrong one first.
    ///
    /// A report `store` holds no place of is with the first, and refused when a
    /// result is about it.
    pub(super) async fn parted(
        &mut self,
        (store, ingest): (&dyn Store, &Ingest<'_>),
        bundle: &Value,
        reports: Vec<Report>,
    ) -> Result<(Vec<Report>, Vec<Report>), Unsettled> {
        let (mut own, mut others) = (Vec::new(), Vec::new());
        for report in reports {
            let theirs = match FhirResourceId::new(&report.id) {
                Ok(id) => match store.binding_of(&report.kind, &id).await? {
                    Some(binding) => self.has(ingest, bundle, &binding.ehr(&id)?).await?,
                    None => true,
                },
                Err(_illegal) => true,
            };
            let part = if theirs { &mut own } else { &mut others };
            part.push(report);
        }
        Ok((own, others))
    }
}
