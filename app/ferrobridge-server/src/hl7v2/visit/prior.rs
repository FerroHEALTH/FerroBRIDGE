// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The visit a patient was in before an A06 or an A07 brought them under another visit
//! number (MRG-5).
//!
//! The two are not joined. An admission opens a visit of its own, so the patient is on the
//! ward, and a release goes back to a visit that is open. The one before stands as it was
//! until its own A03 ends it: the sender is told so, and the failures queue lists it until
//! then. No specification governs what a receiver does with the visit before: our own
//! design.

use ferrobridge_hl7v2::parse::Location;
use fhir_types::codec::Value;

use super::read::PRIOR_VISIT;
use super::stored::{Fault, bound};
use crate::cdr::ids::EhrId;
use crate::facade::Facade;
use crate::facade::ingest::Ingest;
use crate::hl7v2::answer::tally::Tally;
use crate::hl7v2::correction::bundle::of_kind;
use crate::hl7v2::correction::patient::awaits;
use crate::hl7v2::known::open::Open;
use crate::identity::placed::{self, Key};
use crate::identity::recorded::Recorded;
use crate::identity::store::StoreError;
use crate::identity::visit::{Standing, VisitRecord};

/// The reason code of a visit that stands open beside the one that follows it.
const TO_BE_ENDED: &str = "visit-to-be-ended";

/// What the sender of an A06 is told of one that stands open.
const STANDS: &str = "the patient is stored under the visit of PV1-19, and the visit of the number before (MRG-5) stands open beside it, since two visits are not joined: send an A03 for that one, with the time it ended";

/// What the sender of an A07 is told of the visit the patient was admitted in.
const ADMISSION_STANDS: &str = "the patient is stored under the visit of PV1-19, and the visit of the number before (MRG-5) stands open beside it, since two visits are not joined: send an A03 for that one, with the time it ended. When that admission did not take place, send an A07 under its number without MRG, and then an A11";

/// What the sender of an A06 is told that arrives after the A07 which followed it.
const OVERTAKEN: &str = "a later message brought the patient back to the visit of the number before (MRG-5), so the visit of PV1-19 stands open beside that one: send an A03 for the visit of PV1-19, with the time it ended. When that admission did not take place, send an A07 under its number without MRG, and then an A11";

/// What the sender is told of one the bridge does not hold.
const NOT_HELD: &str = "the patient is stored under the visit of PV1-19, and this receiver holds no visit of this patient under the number before (MRG-5), so none is ended: when that visit was sent here under another number, send an A03 for it";

/// The reason code of a visit before that is of another patient.
const OF_ANOTHER: &str = "visit-before-of-another-patient";

/// What the sender is told of one that stands open under another patient.
const ANOTHERS: &str = "the patient is stored under the visit of PV1-19, and this receiver holds no visit of this patient under the number before (MRG-5): the visit open under it is of another patient, so it is not ended. When the two are one person, send the merge of the two patient numbers (A40), and then an A03 for that visit; else correct the patient number (PID-3) or MRG-5";

/// What the sender of an A06 is told that names the account before alone.
const OF_ACCOUNT: &str = "this receiver did not know the visit of PV1-19, so the admission opens it. A visit is not found by its account (MRG-3): when the patient was here under another visit number, send an A03 for that visit, with the time it ended";

/// What the bridge finds under the number before.
#[derive(Debug)]
enum Before {
    /// A visit: its row, and the `Encounter` it is stored as.
    Found {
        /// Its row.
        key: Key,
        /// The logical id of its `Encounter`.
        encounter: String,
        /// Whether a later message was about it, so the patient went back.
        is_overtaken: bool,
    },
    /// An open one in the record of the patient, in this composition.
    Stands(Key, String),
    /// One in the record of the patient to which a later message brought them back.
    Overtaken,
    /// One that is over already.
    Over,
    /// An open one in the record of another patient.
    OfAnother(Key),
    /// None of this patient.
    NotHeld,
    /// The message names the account before (MRG-3) alone.
    Account,
}

/// The visit before the one of a message, as the bridge holds it.
#[derive(Debug)]
pub(super) struct Prior {
    /// Whether the message admits the patient (A06).
    admits: bool,
    /// The `Encounter` of the visit an A07 goes back to.
    back_to: Option<String>,
    /// What stands under the number before.
    before: Before,
}

/// Whether the visit `record` is neither ended nor cancelled.
pub(super) fn is_open(record: &VisitRecord) -> bool {
    record.standing == Standing::Open && record.times.end().is_none()
}

/// Whether an A07 recorded at `at` can bring a patient back to the visit `record`: it was
/// open then, also when a later message ended or cancelled it since.
pub(super) fn takes_back(record: &VisitRecord, at: Recorded) -> bool {
    match record.standing {
        Standing::Open => is_open(record) || record.times.discharged.is_some_and(|end| end > at),
        Standing::Cancelled => record.since >= at,
    }
}

/// Returns what the failures queue knows the visit `key` by while it is to be ended.
pub(super) fn to_be_ended(key: &Key) -> String {
    format!("{}/to-be-ended", key.claim())
}

impl Prior {
    /// Returns the visit before of an A06 that names its account alone.
    pub(super) const fn of_account() -> Self {
        Self {
            admits: true,
            back_to: None,
            before: Before::Account,
        }
    }

    /// Returns what the bridge holds of the visit `key` before the one of a message
    /// recorded at `at`, which is `next` when the bridge knows it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the row cannot be read.
    pub(super) async fn held(
        facade: &Facade,
        key: Key,
        (admits, at): (bool, Recorded),
        next: Option<&VisitRecord>,
    ) -> Result<Self, StoreError> {
        let next = next.filter(|next| !admits && next.standing == Standing::Open);
        let held = placed::read::<VisitRecord>(facade.store(), &key).await?;
        let before = held.map_or(Before::NotHeld, |held| {
            let mut changes = held.record.times.reclassed.iter();
            let is_overtaken = changes.any(|one| one.event.at > at);
            if !is_overtaken && !is_open(&held.record) {
                return Before::Over;
            }
            let encounter = held.record.encounter;
            encounter.map_or(Before::NotHeld, |encounter| Before::Found {
                key,
                encounter,
                is_overtaken,
            })
        });
        Ok(Self {
            admits,
            back_to: next.and_then(|next| next.encounter.clone()),
            before,
        })
    }

    /// Returns this visit as one that stands in a record of the patient of `bundle`, or as
    /// one of another patient: a number can be mistyped or a merge can be missing, so a
    /// person looks, and nobody is asked to end that visit.
    ///
    /// # Errors
    ///
    /// Returns [`Fault`] when an A07 goes back to the visit of another patient, and when the
    /// state or the record cannot be read.
    pub(super) async fn of_patient(
        mut self,
        facade: &Facade,
        ingest: &Ingest<'_>,
        bundle: &Value,
    ) -> Result<Self, Fault> {
        if self.back_to.is_none() && !matches!(self.before, Before::Found { .. }) {
            return Ok(self);
        }
        let own = ehrs_of(ingest, bundle).await?;
        if let Some(encounter) = &self.back_to {
            let (id, binding) = bound(facade, Some(encounter)).await?;
            if !own.contains(&binding.ehr(&id)?) {
                let waits = awaits(ingest, bundle, &binding.container(&id)?).await;
                waits.map_err(Fault::Record)?;
                return Err(Fault::OtherPatient);
            }
        }
        if let Before::Found {
            key,
            encounter,
            is_overtaken,
        } = self.before
        {
            self.before = match bound(facade, Some(&encounter)).await {
                Ok((id, binding)) if !own.contains(&binding.ehr(&id)?) => Before::OfAnother(key),
                Ok(_) if is_overtaken => Before::Overtaken,
                Ok((_, binding)) => Before::Stands(key, binding.versioned_object_uid),
                Err(Fault::Gone) => Before::NotHeld,
                Err(fault) => return Err(fault),
            };
        }
        Ok(self)
    }

    /// Whether the patient is in the visit of the message from then on, so that nobody has to
    /// end that one.
    pub(super) const fn is_followed(&self) -> bool {
        !matches!(self.before, Before::Overtaken | Before::Account)
    }

    /// Notes in `tally` that a visit has to be ended, or that the bridge holds none of the patient before.
    /// `opened` is the visit of the message when that opens it.
    pub(super) fn tell(&self, opened: Option<&Key>, tally: &mut Tally) {
        let at = |field| Location::segment("MRG", 1).with_field(field);
        let (key, composition, why) = match (&self.before, opened) {
            (Before::Account, _) => {
                tally.notices.push((at(3), OF_ACCOUNT));
                return;
            }
            (Before::NotHeld | Before::Found { .. }, _) => {
                tally.notices.push((at(PRIOR_VISIT), NOT_HELD));
                return;
            }
            (Before::Over, _) | (Before::Overtaken, None) => return,
            (Before::OfAnother(key), _) => {
                tally.notices.push((at(PRIOR_VISIT), ANOTHERS));
                tally.open.push(Open {
                    key: format!("{}/of-another-patient", key.claim()),
                    code: OF_ANOTHER,
                    reason: ANOTHERS.into(),
                    composition: None,
                });
                return;
            }
            (Before::Overtaken, Some(key)) => (key, None, OVERTAKEN),
            (Before::Stands(key, composition), _) => {
                let why = if self.admits {
                    STANDS
                } else {
                    ADMISSION_STANDS
                };
                (key, Some(composition.clone()), why)
            }
        };
        tally.notices.push((at(PRIOR_VISIT), why));
        tally.open.push(Open {
            key: to_be_ended(key),
            code: TO_BE_ENDED,
            reason: why.into(),
            composition,
        });
    }
}

/// Returns the EHRs of the patient of `bundle`, none for one nobody knows.
///
/// # Errors
///
/// Returns [`Fault::Record`] when the CDR or the identity source does not answer.
async fn ehrs_of(ingest: &Ingest<'_>, bundle: &Value) -> Result<Vec<EhrId>, Fault> {
    let patients = of_kind(bundle, "Patient");
    let Some((_, _, patient)) = patients.first() else {
        return Ok(Vec::new());
    };
    match ingest.known_ehrs(patient).await {
        Ok(own) => Ok(own),
        Err(refused) if refused.status().is_server_error() => Err(Fault::Record(refused)),
        // NOTE: no specification governs this: our own design; the ingest refuses a patient
        // nobody knows in its own words, and they have no visit here.
        Err(_refused) => Ok(Vec::new()),
    }
}
