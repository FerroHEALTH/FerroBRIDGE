// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A Bundle taken as far as a delivery goes before its first write.
//!
//! The entries are mapped as [`Ingest::ingest_bundle`] maps them and judged
//! by the same steps. Two questions differ, since a delivery's own would
//! write: the identity source is asked what it knows, so it makes no
//! pseudonym, and the EHR is only looked up. No specification governs a trial
//! of a write: our own design.

use fhir_types::codec::Value;
use fhirconnect::engine::outcome::Warning;
use http::StatusCode;
use secrecy::ExposeSecret as _;

use super::entries::{Resolve, Resolved};
use super::reconcile::one_contribution;
use super::refusal::ehr_refusal;
use super::transaction::committable;
use super::{Ingest, Partition, Pending, Provenance, Refused, Skipped, UnmappedEntries};
use crate::cdr::ids::EhrId;
use crate::facade::ingest::arrived::Arrived;
use crate::facade::outcome::{Issue, IssueType};
use crate::facade::patients;
use crate::identity::ehr::{self, Policy};
use crate::identity::person::Person;
use crate::identity::subject::Subject;
use crate::identity_source::PseudonymError;

/// What a digest of a patient number is taken for, so it meets no other
/// digest under the same key.
const NUMBER: &str = "trial-patient";

/// What the identity source knows of the patient of a trial.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Patient {
    /// It knows the patient.
    Known,
    /// It knows no patient by the number.
    Unknown,
}

/// Whether the CDR holds an EHR for the patient of a trial.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Record {
    /// The CDR holds one.
    Held,
    /// The CDR holds none.
    Absent,
    /// The identity source knows the patient and has made no pseudonym for
    /// them, or names none unasked, so the CDR cannot be asked.
    Unasked,
}

/// One entry a trial mapped.
#[derive(Debug, Clone)]
pub struct Tried {
    /// The `resourceType` of the entry.
    pub resource_type: String,
    /// The template of the composition.
    pub template_id: String,
    /// The composition a delivery would commit, as its canonical JSON.
    pub composition: String,
    /// The losses the entry's mapping declared.
    pub losses: Vec<Warning>,
}

/// What a delivery of a Bundle would do.
#[derive(Debug, Default)]
pub struct Trial {
    /// Whether the patient is known, once the identity source answered.
    pub patient: Option<Patient>,
    /// Whether the CDR holds an EHR, once the trial came that far.
    pub record: Option<Record>,
    /// Whether an earlier delivery already stored the Bundle, so a delivery
    /// commits nothing.
    pub repeated: bool,
    /// The entries that mapped, in Bundle order.
    pub entries: Vec<Tried>,
    /// The entries no mapping takes, in Bundle order.
    pub skipped: Vec<Skipped>,
    /// The refusal a delivery ends in.
    pub refused: Option<Refused>,
    /// What the compositions would hold of the Bundle.
    pub arrived: Arrived,
}

/// What the identity source answered about one subject.
#[derive(Clone, PartialEq)]
enum Asked {
    /// It knows no patient by the number in `system`.
    Unknown {
        /// The domain.
        system: String,
        /// The digest of the number, which tells two numbers apart.
        digest: Vec<u8>,
    },
    /// It holds a pseudonym of this person.
    Held(Person),
    /// It knows the patient and names no pseudonym.
    Unnamed {
        /// The domain.
        system: String,
        /// The digest of the number.
        digest: Vec<u8>,
    },
}

/// The resolution of a trial, whose question makes no pseudonym.
struct Known;

#[async_trait::async_trait]
impl Resolve for Known {
    type Person = Asked;

    async fn resolve(
        &self,
        ingest: &Ingest<'_>,
        subject: Subject,
    ) -> Result<Resolved<Asked>, Refused> {
        let Subject::Identified(source) = subject else {
            return Err(Refused::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                Issue::error(IssueType::NotSupported)
                    .diagnosing("a trial takes a patient named by an identifier alone"),
            ));
        };
        let system = source.system().to_owned();
        let digest = ingest.store.digest(NUMBER, source.value().expose_secret());
        let identity = ingest.settings.subject.identity();
        let person = match identity.recorded(&source, &ingest.on_behalf).await {
            Ok(Some(person)) => Asked::Held(person),
            Ok(None) => Asked::Unnamed { system, digest },
            Err(PseudonymError::NotFound { system }) => Asked::Unknown { system, digest },
            Err(error) => return Err(patients::refused(&error)),
        };
        Ok(Resolved {
            person,
            number: None,
        })
    }
}

impl Ingest<'_> {
    /// Returns what [`Ingest::ingest_bundle`] would do with `bundle`, writing
    /// nothing: no pseudonym, no EHR, no CONTRIBUTION and no row of the
    /// identity map. It takes no claim, so it never holds up a delivery.
    ///
    /// The CDR's own validation of the compositions runs at the commit, so a
    /// trial does not meet it.
    pub async fn try_bundle(
        &self,
        bundle: &Value,
        unmapped: UnmappedEntries,
        provenance: &Provenance,
    ) -> Trial {
        let entries = bundle
            .get("entry")
            .and_then(Value::as_array)
            .unwrap_or_default();
        let mut partition = self
            .map_entries(entries, unmapped, provenance, &Known)
            .await;
        let mut trial = Trial {
            patient: partition.subject.as_ref().map(|asked| match asked {
                Asked::Unknown { .. } => Patient::Unknown,
                Asked::Held(_) | Asked::Unnamed { .. } => Patient::Known,
            }),
            ..Trial::default()
        };
        trial.refused = self
            .judge(&mut partition, (provenance, entries), &mut trial)
            .await
            .err();
        trial.arrived = Arrived::of(&partition.mapped, entries, &self.matched);
        for mapped in &partition.mapped {
            match serde_json::to_string(mapped.built.value()) {
                Ok(composition) => trial.entries.push(Tried {
                    resource_type: mapped.inbound.resource_type().to_owned(),
                    template_id: mapped.template_id.clone(),
                    composition,
                    losses: mapped.losses.clone(),
                }),
                Err(error) => {
                    trial.refused = Some(Refused::new(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        Issue::error(IssueType::Exception)
                            .diagnosing(format!("the composition could not be written: {error}")),
                    ));
                    return trial;
                }
            }
        }
        for slot in &partition.pending {
            if let Pending::Skipped(skipped) = slot {
                trial.skipped.push(skipped.clone());
            }
        }
        trial
    }

    /// Returns the EHRs `patient`, a FHIR `Patient`, has, as
    /// [`Ingest::ehrs_of_patient`] does, and asks for no pseudonym.
    ///
    /// # Errors
    ///
    /// Returns the refusals of [`Ingest::ehrs_of_patient`].
    pub async fn known_ehrs(&self, patient: &Value) -> Result<Vec<EhrId>, Refused> {
        let subject = self.subject_of(patient)?;
        match Known.resolve(self, subject).await?.person {
            Asked::Held(person) => self.ehrs_of(&person).await,
            Asked::Unnamed { .. } => Ok(Vec::new()),
            Asked::Unknown { system, .. } => {
                Err(patients::refused(&PseudonymError::NotFound { system }))
            }
        }
    }

    /// Returns the EHR of the current pseudonym of `patient`, a FHIR `Patient`, `None` while
    /// there is none. It asks for no pseudonym and creates nothing.
    ///
    /// # Errors
    ///
    /// Returns the refusals of [`Ingest::ehrs_of_patient`].
    pub async fn current_ehr(&self, patient: &Value) -> Result<Option<EhrId>, Refused> {
        let subject = self.subject_of(patient)?;
        let Asked::Held(person) = Known.resolve(self, subject).await?.person else {
            return Ok(None);
        };
        let held = ehr::held(&self.client, self.store, person.current()).await;
        held.map_err(|error| ehr_refusal(&error))
    }

    /// Takes the mapped `partition` through the steps a delivery takes before
    /// it writes, noting in `trial` what each one found.
    async fn judge(
        &self,
        partition: &mut Partition<Asked>,
        (provenance, entries): (&Provenance, &[Value]),
        trial: &mut Trial,
    ) -> Result<(), Refused> {
        if let Some(Asked::Unknown { system, .. }) = &partition.subject {
            return Err(patients::refused(&PseudonymError::NotFound {
                system: system.clone(),
            }));
        }
        let (asked, sources) = committable(partition, provenance, (entries, &self.matched))?;
        super::nodes::mark_each(
            self.store,
            provenance,
            (entries, &self.attributions),
            &mut partition.mapped,
        )?;
        let (known, committed) = self.recorded_of(&sources).await?;
        let consumed = known.iter().flatten().count();
        if (consumed > 0 && consumed == known.len()) || one_contribution(&committed).is_some() {
            trial.repeated = true;
            return Ok(());
        }
        self.unseen(provenance, &partition.mapped, &known, &committed)
            .await?;
        let Asked::Held(person) = asked else {
            trial.record = Some(Record::Unasked);
            return self.no_update(&partition.mapped);
        };
        let held = match self.changed_in(&person, &partition.mapped).await? {
            Some(standing) => Some(standing),
            None => ehr::held(&self.client, self.store, person.current())
                .await
                .map_err(|error| ehr_refusal(&error))?,
        };
        if let Some(ehr_id) = held {
            trial.record = Some(Record::Held);
            self.changes(&ehr_id, &mut partition.mapped, provenance)
                .await?;
            return Ok(());
        }
        trial.record = Some(Record::Absent);
        match self.settings.ehr_policy {
            Policy::CreateOnFirstWrite => Ok(()),
            Policy::Existing => Err(ehr_refusal(
                &ehr::none_under(&self.client, self.store, &person).await,
            )),
        }
    }
}
