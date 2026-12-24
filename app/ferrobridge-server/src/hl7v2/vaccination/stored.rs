// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The vaccinations of one message against the ones the bridge stored: which
//! are new, which change a composition, which delete one, and which say what
//! the record holds already.
//!
//! What the message does is decided before the ingest and handed to it, so
//! one message stays one CONTRIBUTION. The rows are written after the commit.
//! When that fails the message is answered so that its sender sends it again,
//! and the ingest then finds it committed and the rows are written.

use std::collections::{BTreeMap, BTreeSet};

use ferrobridge_hl7v2::parse::Message;
use fhir_types::codec::Value;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;

use super::plan::{self, Action, Plan, decide};
use super::read::{Administration, administrations};
use super::{RXA, is_vaccination_message};
use crate::cdr::ids::EhrId;
use crate::facade::Facade;
use crate::facade::ingest::refusal::store_refusal;
use crate::facade::ingest::{Ingest, Ingested, Refused, Update};
use crate::identity::FhirResourceId;
use crate::identity::claims::Claim;
use crate::identity::placed::{self, Key};
use crate::identity::store::StoreError;
use crate::identity::vaccination::{Dose, Standing, VaccinationRecord};

/// The R4 type a vaccination is mapped as.
const IMMUNIZATION: &str = "Immunization";

/// Why the vaccinations of a message are refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// One lacks its vaccine (RXA-5) or its time (RXA-3).
    Incomplete,
    /// MSH-7 names no instant, so the message has no place among the others.
    Unordered,
    /// One is changed or deleted, and its order has no number (ORC-3).
    Unnumbered,
    /// One is deleted that this receiver never stored.
    Unknown,
    /// One is changed or deleted, and its number names several.
    Ambiguous,
    /// One stands in the record of another patient.
    OtherPatient,
    /// One stands, and the identity map no longer says where.
    Gone,
    /// Another message about it is being stored now.
    Busy,
    /// An RXA of another message than a VXU changes or deletes one.
    NoVaccinationMessage,
}

/// A refusal of the vaccinations of a message, at the field that shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refusal {
    /// Why.
    pub why: Why,
    /// The segment, its place among the segments of its id, and the field.
    pub at: (&'static str, usize, usize),
}

impl Refusal {
    /// The refusal of the RXA at `sequence`, shown by its `field`.
    pub(super) const fn of(why: Why, sequence: usize, field: usize) -> Self {
        Self {
            why,
            at: (RXA, sequence, field),
        }
    }
}

/// Why the vaccinations of a message could not be settled.
#[derive(Debug)]
pub enum Unsettled {
    /// The message is refused.
    Refused(Refusal),
    /// The identity map, the identity source or the CDR refused.
    Upstream(Refused),
}

impl From<StoreError> for Unsettled {
    fn from(error: StoreError) -> Self {
        Self::Upstream(store_refusal(&error))
    }
}

/// The row of one order number and what the message leaves in it.
#[derive(Debug)]
struct Row {
    /// What it is found by.
    key: Key,
    /// The revision it was read at.
    after: Option<i64>,
    /// The vaccinations it holds once the message is stored.
    record: VaccinationRecord,
    /// The doses this message sets, by their place.
    set: BTreeMap<usize, Set>,
}

/// What a message sets of one dose.
#[derive(Debug)]
struct Set {
    /// The `fullUrl` of the entry that stores it, `None` for a deletion.
    entry: Option<String>,
    /// The dose before the message, `None` for a new one.
    before: Option<Dose>,
}

/// What a message does to the vaccinations the bridge knows.
#[derive(Debug, Default)]
pub struct Settling<'f> {
    /// The entries that say nothing new or delete, which are not mapped.
    passed: BTreeSet<usize>,
    /// The entries that change a composition.
    updates: BTreeMap<usize, Update>,
    /// The compositions that are deleted.
    withdrawals: Vec<HierObjectId>,
    /// The EHR of the message's patient, when a known vaccination asked for it.
    ehr: Option<EhrId>,
    /// Whether no vaccination of the message is left to map.
    whole: bool,
    /// The rows.
    rows: Vec<Row>,
    /// The claim on the numbers, so no other message changes them meanwhile.
    claim: Option<Claim<'f>>,
}

/// The entries of `bundle` that hold an `Immunization`: the place and the
/// `fullUrl` of each.
fn immunizations(bundle: &Value) -> Vec<(usize, String)> {
    let entries = bundle
        .get("entry")
        .and_then(Value::as_array)
        .unwrap_or_default();
    entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| {
            entry
                .get("resource")
                .and_then(|resource| resource.get("resourceType"))
                .and_then(Value::as_str)
                == Some(IMMUNIZATION)
        })
        .map(|(place, entry)| {
            let url = entry.get("fullUrl").and_then(Value::as_str);
            (place, url.unwrap_or_default().to_owned())
        })
        .collect()
}

/// The `Patient` of `bundle`.
fn patient(bundle: &Value) -> Option<&Value> {
    bundle
        .get("entry")?
        .as_array()?
        .iter()
        .filter_map(|entry| entry.get("resource"))
        .find(|resource| resource.get("resourceType").and_then(Value::as_str) == Some("Patient"))
}

/// Returns the refusal of the first RXA of `message` that R4 has no
/// `Immunization` for: it lacks its vaccine or its time.
fn incomplete(message: &Message) -> Refusal {
    let administrations = message
        .segments()
        .iter()
        .filter(|segment| segment.id() == RXA);
    (1_usize..)
        .zip(administrations)
        .find_map(|(sequence, segment)| {
            [5, 3]
                .into_iter()
                .find(|field| {
                    !segment
                        .field(*field)
                        .is_some_and(ferrobridge_hl7v2::parse::Field::is_valued)
                })
                .map(|field| Refusal::of(Why::Incomplete, sequence, field))
        })
        .unwrap_or(Refusal::of(Why::Incomplete, 1, 5))
}

/// Settles what `message`, whose maps wrote `bundle`, does to the vaccinations
/// `facade` stored before, asking `ingest` whose record they stand in.
///
/// `sender` is the sending application and facility of the message's route.
/// A message that carries no vaccination settles nothing.
///
/// # Errors
///
/// Returns [`Unsettled`] for a message a person or its sender has to look at,
/// and for a map, an index or a CDR that did not answer. Nothing is stored
/// then.
pub async fn settle<'f>(
    facade: &'f Facade,
    ingest: &Ingest<'_>,
    (message, bundle): (&Message, &Value),
    sender: (&str, &str),
) -> Result<Settling<'f>, Unsettled> {
    let mut settling = Settling::default();
    if !is_vaccination_message(message) {
        return Ok(settling);
    }
    let store = facade.store();
    let found = administrations(message, sender, store).ok_or(Unsettled::Refused(Refusal {
        why: Why::Unordered,
        at: ("MSH", 1, 7),
    }))?;
    let entries = immunizations(bundle);
    if found.len() != entries.len() {
        return Err(Unsettled::Refused(incomplete(message)));
    }
    let keys: Vec<Option<Key>> = found
        .iter()
        .map(|one| {
            one.number
                .map(|(issuer, number)| Key::of::<VaccinationRecord>(store, issuer, number))
        })
        .collect();
    let first = found.first().map_or(1, |one| one.sequence);
    let claimed: BTreeSet<String> = keys.iter().flatten().map(claim_key).collect();
    settling.claim = Some(
        facade
            .claims()
            .claim(claimed)
            .map_err(|_held| Unsettled::Refused(Refusal::of(Why::Busy, first, 21)))?,
    );
    for ((one, key), entry) in found.iter().zip(keys).zip(&entries) {
        let Some(key) = key else {
            if one.said.action != Action::Add {
                return Err(Unsettled::Refused(Refusal {
                    why: Why::Unnumbered,
                    at: ("ORC", one.sequence, 3),
                }));
            }
            continue;
        };
        let place = settling.row(facade, key).await?;
        settling
            .apply(facade, (ingest, bundle), one, (place, entry))
            .await?;
    }
    settling.whole = !entries.is_empty()
        && entries
            .iter()
            .all(|(place, _)| settling.passed.contains(place));
    Ok(settling)
}

/// The claim key of the number `key` names.
fn claim_key(key: &Key) -> String {
    let digest = crate::identity::vaccination::Digest::of(key.digest());
    format!("placed.{}/{digest}", key.kind())
}

impl<'f> Settling<'f> {
    /// Returns the place of the row `key` names, read once.
    async fn row(&mut self, facade: &'f Facade, key: Key) -> Result<usize, StoreError> {
        if let Some(place) = self.rows.iter().position(|row| row.key == key) {
            return Ok(place);
        }
        let held = placed::read::<VaccinationRecord>(facade.store(), &key).await?;
        let (after, record) = held.map_or_else(
            || (None, VaccinationRecord::default()),
            |held| (Some(held.revision), held.record),
        );
        self.rows.push(Row {
            key,
            after,
            record,
            set: BTreeMap::new(),
        });
        Ok(self.rows.len().saturating_sub(1))
    }

    /// Takes in what `one` does to the row at `row`, whose entry is `entry`.
    async fn apply(
        &mut self,
        facade: &'f Facade,
        (ingest, bundle): (&Ingest<'_>, &Value),
        one: &Administration<'_>,
        (row, (position, url)): (usize, &(usize, String)),
    ) -> Result<(), Unsettled> {
        let refuse = |why| Unsettled::Refused(Refusal::of(why, one.sequence, 21));
        let Some(held) = self.rows.get(row) else {
            return Ok(());
        };
        let plan = decide(&held.record, &one.said).map_err(|refusal| {
            refuse(match refusal {
                plan::Refusal::Unknown => Why::Unknown,
                plan::Refusal::Ambiguous => Why::Ambiguous,
            })
        })?;
        let (Plan::Change(index) | Plan::Withdraw(index) | Plan::Pass(index)) = plan else {
            self.create(row, one, url);
            return Ok(());
        };
        let Some(dose) = held.record.doses.get(index).cloned() else {
            return Ok(());
        };
        if held.set.contains_key(&index) {
            // NOTE: no specification governs this: our own design; one message that says two things of
            // one vaccination does not say which one holds.
            let deletes = one.said.action == Action::Delete;
            if plan != Plan::Pass(index) || deletes != (dose.standing == Standing::Deleted) {
                return Err(refuse(Why::Ambiguous));
            }
            self.passed.insert(*position);
            return Ok(());
        }
        let id = FhirResourceId::new(&dose.immunization).map_err(|_illegal| refuse(Why::Gone))?;
        let binding = facade
            .store()
            .binding_of(IMMUNIZATION, &id)
            .await?
            .ok_or_else(|| refuse(Why::Gone))?;
        if !self
            .is_of_patient(ingest, bundle, &binding.ehr(&id)?)
            .await?
        {
            return Err(refuse(Why::OtherPatient));
        }
        let entry = match plan {
            Plan::Change(_) => {
                self.updates.insert(*position, Update { id, binding });
                Some(url.clone())
            }
            Plan::Withdraw(_) => {
                self.withdrawals.push(binding.container(&id)?);
                self.passed.insert(*position);
                None
            }
            Plan::Pass(_) | Plan::Create => {
                self.passed.insert(*position);
                return Ok(());
            }
        };
        let Some(held) = self.rows.get_mut(row) else {
            return Ok(());
        };
        if let Some(standing) = held.record.doses.get_mut(index) {
            standing.at = one.said.at;
            if one.said.action == Action::Delete {
                standing.standing = Standing::Deleted;
            } else {
                standing.what = one.said.what.clone();
                standing.content = one.said.content.clone();
            }
            let before = Some(dose);
            held.set.insert(index, Set { entry, before });
        }
        Ok(())
    }

    /// Adds the vaccination `one`, whose entry is at `url`, to the row at
    /// `row`.
    fn create(&mut self, row: usize, one: &Administration<'_>, url: &str) {
        let Some(row) = self.rows.get_mut(row) else {
            return;
        };
        let set = Set {
            entry: Some(url.to_owned()),
            before: None,
        };
        row.set.insert(row.record.doses.len(), set);
        row.record.doses.push(Dose {
            immunization: String::new(),
            what: one.said.what.clone(),
            content: one.said.content.clone(),
            at: one.said.at,
            standing: Standing::Recorded,
        });
    }

    /// Whether `ehr` is the EHR of the patient `bundle` names, asked once.
    async fn is_of_patient(
        &mut self,
        ingest: &Ingest<'_>,
        bundle: &Value,
        ehr: &EhrId,
    ) -> Result<bool, Unsettled> {
        if self.ehr.is_none()
            && let Some(patient) = patient(bundle)
        {
            self.ehr = ingest
                .ehr_of_patient(patient)
                .await
                .map_err(Unsettled::Upstream)?;
        }
        Ok(self.ehr.as_ref() == Some(ehr))
    }

    /// Returns `ingest` doing what the message does: passing over what says
    /// nothing new, changing and deleting what stands.
    #[must_use]
    pub fn apply_to<'i>(&self, ingest: Ingest<'i>) -> Ingest<'i> {
        if self.rows.is_empty() {
            return ingest;
        }
        ingest
            .with_matched(self.passed.clone())
            .with_updates(self.updates.clone())
            .with_withdrawals(self.withdrawals.clone())
    }

    /// Returns the EHR in which nothing is left to do but the deletions, when
    /// the message leaves no vaccination to map.
    #[must_use]
    pub const fn settled_in(&self) -> Option<&EhrId> {
        if self.whole { self.ehr.as_ref() } else { None }
    }

    /// Records what `ingested` stored in the rows of the message.
    ///
    /// Answers `false` when another replica changed one of them meanwhile.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when a row cannot be written.
    pub async fn record(self, facade: &Facade, ingested: &Ingested) -> Result<bool, StoreError> {
        // The claim is held until the rows are written.
        let _claim = self.claim;
        let stored: BTreeMap<&str, &FhirResourceId> = ingested
            .committed()
            .map(|entry| (entry.full_url.as_str(), &entry.id))
            .collect();
        for mut row in self.rows {
            for (index, set) in &row.set {
                let (Some(dose), Some(url)) =
                    (row.record.doses.get_mut(*index), set.entry.as_deref())
                else {
                    continue;
                };
                // NOTE: no specification governs this: our own design; an entry no mapping took was not
                // stored, so its dose stays as it was and a new one is not known.
                match (stored.get(url), &set.before) {
                    (Some(id), _) => id.as_str().clone_into(&mut dose.immunization),
                    (None, Some(before)) => dose.clone_from(before),
                    (None, None) => {}
                }
            }
            row.record
                .doses
                .retain(|dose| !dose.immunization.is_empty());
            if row.set.is_empty() || (row.after.is_none() && row.record.doses.is_empty()) {
                continue;
            }
            if !placed::write(facade.store(), &row.key, &row.record, row.after).await? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}
