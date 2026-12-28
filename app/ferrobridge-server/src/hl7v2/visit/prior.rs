// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The visit a patient was in before an A06 admitted them under a new visit number
//! (MRG-5).
//!
//! The two are not joined. The admission opens a visit of its own, so the patient is on the
//! ward, and the one before stands as it was until its own A03 ends it. The sender is told
//! so, and the failures queue lists it until then. No specification governs what a
//! receiver does with the visit before: our own design.

use ferrobridge_hl7v2::parse::Location;
use fhir_types::codec::Value;

use super::read::PRIOR_VISIT;
use super::stored::{Fault, bound};
use crate::facade::Facade;
use crate::facade::ingest::Ingest;
use crate::hl7v2::answer::tally::Tally;
use crate::hl7v2::known::open::Open;
use crate::identity::placed::{self, Key};
use crate::identity::store::StoreError;
use crate::identity::visit::{Standing, VisitRecord};

/// The reason code of a visit that stands open beside the one that follows it.
const TO_BE_ENDED: &str = "visit-to-be-ended";

/// What the sender is told of one that stands open.
const STANDS: &str = "the patient is stored under the new visit number (PV1-19), and the visit of the number before (MRG-5) stands open beside it, since two visits are not joined: send an A03 for that one, with the time it ended";

/// What the sender is told of one the bridge does not hold.
const NOT_HELD: &str = "the patient is stored under the new visit number (PV1-19), and this receiver holds no visit of this patient under the number before (MRG-5), so none is ended: when that visit was sent here under another number, send an A03 for it";

/// The visit under the number before.
#[derive(Debug)]
pub(super) enum Prior {
    /// It is open: its row, and the `Encounter` it is stored as.
    Open(Key, String),
    /// It is open in the record of the patient, in this composition.
    Stands(Key, String),
    /// The bridge holds none of this patient.
    NotHeld,
}

/// Whether the visit `record` is neither ended nor cancelled.
pub(super) fn is_open(record: &VisitRecord) -> bool {
    record.standing == Standing::Open && record.times.end().is_none()
}

/// Returns what the failures queue knows the visit `key` by while it is to be ended.
pub(super) fn to_be_ended(key: &Key) -> String {
    format!("{}/to-be-ended", key.claim())
}

impl Prior {
    /// Returns what the bridge holds of the visit `key`, `None` when it is over already.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the row cannot be read.
    pub(super) async fn held(facade: &Facade, key: Key) -> Result<Option<Self>, StoreError> {
        let Some(held) = placed::read::<VisitRecord>(facade.store(), &key).await? else {
            return Ok(Some(Self::NotHeld));
        };
        if !is_open(&held.record) {
            return Ok(None);
        }
        let encounter = held.record.encounter;
        Ok(Some(encounter.map_or(Self::NotHeld, |encounter| {
            Self::Open(key, encounter)
        })))
    }

    /// Returns this visit as one that stands in a record of `patient`, and as one the
    /// bridge does not hold when it stands in none: a number can be mistyped, and nobody
    /// is asked to end the visit of another patient.
    ///
    /// # Errors
    ///
    /// Returns [`Fault`] when the state or the record cannot be read.
    pub(super) async fn of_patient(
        self,
        facade: &Facade,
        ingest: &Ingest<'_>,
        patient: Option<&Value>,
    ) -> Result<Self, Fault> {
        let (Self::Open(key, encounter), Some(patient)) = (self, patient) else {
            return Ok(Self::NotHeld);
        };
        let (id, binding) = match bound(facade, Some(&encounter)).await {
            Ok(bound) => bound,
            Err(Fault::Gone) => return Ok(Self::NotHeld),
            Err(fault) => return Err(fault),
        };
        let own = match ingest.known_ehrs(patient).await {
            Ok(own) => own,
            Err(refused) if refused.status().is_server_error() => {
                return Err(Fault::Record(refused));
            }
            // NOTE: no specification governs this: our own design; the ingest refuses a patient
            // nobody knows in its own words, and they have no visit here.
            Err(_refused) => return Ok(Self::NotHeld),
        };
        Ok(if own.contains(&binding.ehr(&id)?) {
            Self::Stands(key, binding.versioned_object_uid)
        } else {
            Self::NotHeld
        })
    }

    /// Notes in `tally` that the visit has to be ended, or that the bridge holds none.
    pub(super) fn tell(&self, tally: &mut Tally) {
        let at = Location::segment("MRG", 1).with_field(PRIOR_VISIT);
        let Self::Stands(key, composition) = self else {
            tally.notices.push((at, NOT_HELD));
            return;
        };
        tally.notices.push((at, STANDS));
        tally.open.push(Open {
            key: to_be_ended(key),
            code: TO_BE_ENDED,
            reason: STANDS.into(),
            composition: Some(composition.clone()),
        });
    }
}
