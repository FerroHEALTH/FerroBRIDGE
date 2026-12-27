// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The allergies of a message, held against the record: what is new, what is a
//! new version, what is deleted, and what a person is told instead.
//!
//! An allergy never refuses the message it stands in, since that brings the
//! patient and the visit too. The record is changed only where its latest version
//! is the one the bridge wrote, so what a clinician corrected stays as it is. No
//! specification governs this: our own design.

use std::borrow::Cow;
use std::collections::BTreeMap;

use ferrobridge_hl7v2::parse::Location;
use http::StatusCode;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;

use super::allergies::{ALLERGY, Act, Found, Place, Said, Word, deleted, find, said};
use super::open::{Changed, Open};
use super::{About, Note, Settling, Stands, Unsettled, Why, digest, ehrs_of, first, row, stands};
use crate::cdr::ids::EhrId;
use crate::facade::Facade;
use crate::facade::ingest::{EntryOutcome, Ingest, Ingested, Refused, Update};
use crate::hl7v2::exchange::Run;
use crate::hl7v2::times;
use crate::identity::allergy::{Allergies, Allergy};
use crate::identity::placed::{self, Key};
use crate::identity::store::StoreError;

/// What the digest of a patient's numbers is taken for, by which a message claims
/// the allergies of a patient the bridge may not know yet.
const PATIENT: &str = "placed.allergies.patient";

/// The allergies of one EHR of the patient, as the message leaves them.
#[derive(Debug)]
struct Kept {
    /// What the row is found by.
    key: Key,
    /// The revision it was read at.
    after: Option<i64>,
    /// The allergies.
    held: Allergies,
    /// Whether the message changes the row.
    changed: bool,
}

/// An allergy that is stored, once it is.
#[derive(Debug)]
struct Pending {
    /// The `fullUrl` of its entry.
    url: String,
    /// What is remembered of it.
    allergy: Allergy,
    /// The row and the place it takes, `None` for a new one.
    place: Option<(usize, usize)>,
}

/// A composition that is deleted.
#[derive(Debug, Clone)]
struct Removal {
    /// Its EHR.
    ehr_id: EhrId,
    /// Its container.
    container: HierObjectId,
    /// The version it has to stand at.
    version: String,
}

/// What a message does to the allergies of its patient.
#[derive(Debug, Default)]
pub(super) struct Rows {
    /// The rows of the patient's EHRs.
    ehrs: Vec<Kept>,
    /// The allergies that are stored.
    pending: Vec<Pending>,
    /// The entries that make a new version of one that stands.
    updates: BTreeMap<usize, Update>,
    /// The compositions that are deleted.
    removals: Vec<Removal>,
    /// What a changed allergy is remembered as once the record says the same, by
    /// what the queue knows it by.
    adopted: BTreeMap<String, ((usize, usize), Allergy)>,
    /// The segments the answer names already or that ask for nothing more.
    handled: Vec<(String, usize)>,
}

impl Rows {
    /// Returns the entries that make a new version of one that stands.
    pub(super) const fn updates(&self) -> &BTreeMap<usize, Update> {
        &self.updates
    }

    /// Returns `ingest` deleting what the message deletes.
    pub(super) fn apply_to<'i>(&self, ingest: Ingest<'i>) -> Ingest<'i> {
        self.removals.iter().fold(ingest, |ingest, one| {
            ingest
                .also_withdrawing(one.ehr_id.clone(), one.container.clone())
                .withdrawn_at(&one.container, one.version.clone())
        })
    }

    /// Remembers each of `corrected`, changed allergies of which the record says
    /// what the message says.
    pub(super) fn adopt(&mut self, corrected: &[String]) {
        for key in corrected {
            if let Some((place, allergy)) = self.adopted.remove(key) {
                self.put(place, allergy);
            }
        }
    }

    /// Puts `allergy` at `place`.
    fn put(&mut self, (row, index): (usize, usize), allergy: Allergy) {
        if let Some(row) = self.ehrs.get_mut(row)
            && let Some(slot) = row.held.allergies.get_mut(index)
        {
            *slot = allergy;
            row.changed = true;
        }
    }

    /// Writes the rows as the message leaves them, `ingested` being what it stored.
    ///
    /// Answers `false` when another replica changed one of them meanwhile.
    pub(super) async fn record(
        mut self,
        facade: &Facade,
        ingested: Option<&Ingested>,
    ) -> Result<bool, StoreError> {
        let mut fresh = Vec::new();
        for pending in std::mem::take(&mut self.pending) {
            let committed = ingested.and_then(|ingested| {
                ingested.entries().iter().find_map(|outcome| match outcome {
                    EntryOutcome::Committed(one) if one.full_url == pending.url => Some(one),
                    _ => None,
                })
            });
            let Some(committed) = committed else {
                continue;
            };
            let allergy = Allergy {
                resource: Some(committed.id.as_str().to_owned()),
                version: Some(committed.version.value().to_owned()),
                ..pending.allergy
            };
            match pending.place {
                Some(place) => self.put(place, allergy),
                None => fresh.push(allergy),
            }
        }
        if let Some(ingested) = ingested.filter(|_| !fresh.is_empty()) {
            let key = Key::of_ehr::<Allergies>(facade.store(), ingested.ehr_id());
            let known = self.ehrs.iter().position(|row| row.key == key);
            let place = if let Some(place) = known {
                place
            } else {
                let (after, held) = row::<Allergies>(facade, &key).await?;
                self.ehrs.push(Kept {
                    key,
                    after,
                    held,
                    changed: false,
                });
                self.ehrs.len().saturating_sub(1)
            };
            if let Some(row) = self.ehrs.get_mut(place) {
                // A message sent again finds what its first delivery stored.
                (row.held.allergies)
                    .retain(|one| fresh.iter().all(|new| new.resource != one.resource));
                row.held.allergies.extend(fresh);
                row.changed = true;
            }
        }
        for row in self.ehrs.iter().filter(|row| row.changed) {
            if !placed::write(facade.store(), &row.key, &row.held, row.after).await? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// How an allergy the bridge stored stands in the record.
enum Latest {
    /// At the version the bridge wrote.
    Ours(Box<Update>, String),
    /// At another one.
    Another(Box<Update>, String),
    /// Nowhere.
    Gone,
}

/// Returns how `one`, an allergy of a patient whose EHRs are `ehrs`, stands.
async fn latest(
    facade: &Facade,
    ingest: &Ingest<'_>,
    one: &Allergy,
    ehrs: &[EhrId],
) -> Result<Latest, Unsettled> {
    let id = one.resource.as_deref().unwrap_or_default();
    let Stands::Here(update) = stands(facade, (ALLERGY, id), ehrs).await? else {
        return Ok(Latest::Gone);
    };
    let binding = &update.binding;
    let (ehr, container) = (binding.ehr(&update.id)?, binding.container(&update.id)?);
    match ingest.latest(&ehr, &container).await {
        Ok((version, _)) if one.version.as_deref() == Some(version.value()) => {
            Ok(Latest::Ours(update, version.value().to_owned()))
        }
        Ok((version, _)) => Ok(Latest::Another(update, version.value().to_owned())),
        Err(refused) => match refused.status() {
            StatusCode::GONE | StatusCode::NOT_FOUND => Ok(Latest::Gone),
            // An author is still writing it, so it is no longer what the bridge wrote.
            StatusCode::CONFLICT => Ok(Latest::Another(
                update,
                one.version.clone().unwrap_or_default(),
            )),
            _ => Err(Unsettled::Upstream(refused)),
        },
    }
}

/// Whether the message that says `one` is older than the last about `known`.
fn is_late(one: &Allergy, known: &Allergy) -> bool {
    one.at.zip(known.at).is_some_and(|(one, known)| one < known)
}

/// The state of one message while its allergies are settled.
struct Step<'a> {
    /// The place of the allergy in the message.
    place: &'a Place,
    /// What the message says of it.
    said: &'a Said,
    /// What the queue knows a thing about this allergy by when none stands.
    key: String,
}

impl<'f> Settling<'f> {
    /// Tells the sender `word` at `at`, and lists it for a person under `key`.
    fn word(&mut self, word: Word, at: Location, (key, composition): (String, Option<String>)) {
        let (code, reason) = word.told();
        self.notes.push((at, Note::Allergy(word)));
        self.open.push(Open {
            key: format!("{key}/{code}"),
            code,
            reason: Cow::Borrowed(reason),
            composition,
        });
    }

    /// Passes over the allergy of `step`, and tells `word` of it.
    fn aside(&mut self, step: &Step<'_>, word: Word) {
        let Step { place, .. } = *step;
        self.passed.insert(place.position);
        let segment = (place.segment.to_owned(), place.sequence);
        self.allergies.handled.push(segment);
        let at = Location::segment(place.segment, place.sequence);
        let at = match word {
            Word::Erroneous => at.with_field(17),
            Word::NoAction | Word::UnknownUpdate | Word::UnknownDelete => at.with_field(6),
            _ => at.with_field(3),
        };
        self.word(word, at, (step.key.clone(), None));
    }

    /// Returns the segments the answer names already or that ask for nothing more.
    pub(in crate::hl7v2) fn handled(&self) -> &[(String, usize)] {
        &self.allergies.handled
    }

    /// Deletes through `ingest` what the message deletes, for one that stores
    /// nothing else.
    ///
    /// # Errors
    ///
    /// Returns the CDR's refusal.
    pub(in crate::hl7v2) async fn delete(&self, ingest: &Ingest<'_>) -> Result<(), Refused> {
        for one in &self.allergies.removals {
            let container = std::slice::from_ref(&one.container);
            ingest.withdraw(&one.ehr_id, container).await?;
        }
        Ok(())
    }

    /// Holds each allergy of the message against those the record of the patient
    /// has.
    pub(super) async fn allergies(
        &mut self,
        facade: &'f Facade,
        ingest: &Ingest<'_>,
        about: About<'_>,
        run: Run,
    ) -> Result<(), Unsettled> {
        let About {
            message,
            bundle,
            zones,
            sender,
            allergies: places,
            unmapped,
            provenance,
        } = about;
        let store = facade.store();
        let at = times::recorded(message, zones);
        let told: Vec<(&Place, Said)> = places
            .iter()
            .filter_map(|place| {
                let mut one = said(message, place, sender, store)?;
                one.allergy.at = at;
                Some((place, one))
            })
            .collect();
        let Some((first_place, _)) = told.first() else {
            return Ok(());
        };
        self.brought
            .extend(told.iter().map(|(place, _)| place.position));
        let patient = first(message, "PID").and_then(|segment| segment.field(3));
        let patient = patient.map(ferrobridge_hl7v2::parse::Field::written);
        let patient = digest(store, PATIENT, patient);
        let ehrs = ehrs_of(ingest, bundle, run).await?;
        let keys: Vec<Key> = (ehrs.iter())
            .map(|ehr| Key::of_ehr::<Allergies>(store, ehr))
            .collect();
        let claimed = [format!("{PATIENT}/{patient}")]
            .into_iter()
            .chain(keys.iter().map(Key::claim));
        let shown = Location::segment(first_place.segment, first_place.sequence);
        self.claim(facade, (claimed, run), &shown).await?;
        let (held, at_row) = self.standing_allergies(facade, keys).await?;
        let named: Vec<&Allergy> = told.iter().map(|(_, one)| &one.allergy).collect();
        let found = find(&held, &named);
        for ((place, one), found) in told.iter().zip(&found) {
            let allergen = one
                .allergy
                .allergen
                .as_ref()
                .or(one.allergy.number.as_ref());
            let allergen = allergen.map_or_default(ToString::to_string);
            let step = Step {
                place,
                said: one,
                key: format!("allergy/{patient}/{allergen}"),
            };
            let act = match one.act {
                Ok(act) => act,
                Err(word) => {
                    self.aside(&step, word);
                    continue;
                }
            };
            match *found {
                Found::Twice => self.quietly(place),
                Found::Several => self.aside(&step, Word::Unclear),
                Found::New => self.fresh(&step, act, deleted(&held, &one.allergy)),
                Found::Held(index) | Found::Other(index) => {
                    let Some((known, slot)) = held.get(index).zip(at_row.get(index)) else {
                        continue;
                    };
                    let is_same = matches!(*found, Found::Held(_));
                    if is_late(&one.allergy, known) && !(is_same && act != Act::Delete) {
                        self.aside(&step, Word::Late);
                        continue;
                    }
                    let latest = latest(facade, ingest, known, &ehrs).await?;
                    self.one(&step, (act, is_same), (known, *slot), latest)?;
                }
            }
        }
        self.left_out(&told, &held, &found, at.as_ref());
        self.kept_out(
            ingest,
            (bundle, unmapped, provenance),
            &told,
            &patient.to_string(),
        )
        .await
    }

    /// Reads the allergies of the rows `keys` name, and returns them with the row and
    /// the place each has.
    async fn standing_allergies(
        &mut self,
        facade: &Facade,
        keys: Vec<Key>,
    ) -> Result<(Vec<Allergy>, Vec<(usize, usize)>), StoreError> {
        let (mut held, mut places) = (Vec::new(), Vec::new());
        for key in keys {
            let (after, record) = row::<Allergies>(facade, &key).await?;
            for (index, one) in record.allergies.iter().enumerate() {
                held.push(one.clone());
                places.push((self.allergies.ehrs.len(), index));
            }
            self.allergies.ehrs.push(Kept {
                key,
                after,
                held: record,
                changed: false,
            });
        }
        Ok((held, places))
    }

    /// Passes over the allergy at `place`, of which there is nothing to tell.
    fn quietly(&mut self, place: &Place) {
        self.passed.insert(place.position);
        let segment = (place.segment.to_owned(), place.sequence);
        self.allergies.handled.push(segment);
    }

    /// Settles an allergy of the message none that stands is, `gone` being the one
    /// its sender deleted before.
    fn fresh(&mut self, step: &Step<'_>, act: Act, gone: Option<&Allergy>) {
        match act {
            Act::State | Act::Same => {
                if gone.is_some_and(|gone| is_late(&step.said.allergy, gone)) {
                    self.aside(step, Word::Late);
                    return;
                }
                self.allergies.pending.push(Pending {
                    url: step.place.url.clone(),
                    allergy: step.said.allergy.clone(),
                    place: None,
                });
            }
            Act::Update => self.aside(step, Word::UnknownUpdate),
            Act::Delete if gone.is_some() => self.quietly(step.place),
            Act::Delete => self.aside(step, Word::UnknownDelete),
        }
    }

    /// Settles an allergy of the message that is `known`, which stands as `latest`
    /// says.
    fn one(
        &mut self,
        step: &Step<'_>,
        (act, is_same): (Act, bool),
        (known, slot): (&Allergy, (usize, usize)),
        latest: Latest,
    ) -> Result<(), Unsettled> {
        let position = step.place.position;
        let segment = (step.place.segment.to_owned(), step.place.sequence);
        let next = |version: String| Allergy {
            resource: known.resource.clone(),
            version: Some(version),
            number: step
                .said
                .allergy
                .number
                .clone()
                .or_else(|| known.number.clone()),
            ..step.said.allergy.clone()
        };
        let resource = known.resource.clone().unwrap_or_default();
        let key = format!("allergy/{resource}/{}", step.said.allergy.content);
        let at = Location::segment(step.place.segment, step.place.sequence).with_field(3);
        self.passed.insert(position);
        match latest {
            Latest::Ours(update, version) if act == Act::Delete => {
                self.allergies.handled.push(segment);
                self.allergies.removals.push(Removal {
                    ehr_id: update.binding.ehr(&update.id)?,
                    container: update.binding.container(&update.id)?,
                    version,
                });
                let gone = Allergy {
                    resource: None,
                    ..next(String::new())
                };
                self.allergies.put(slot, gone);
            }
            Latest::Ours(..) if is_same => {}
            Latest::Ours(..) if act == Act::Same => self.aside(step, Word::Unclear),
            Latest::Ours(update, version) => {
                self.passed.remove(&position);
                self.allergies.updates.insert(position, *update);
                self.allergies.pending.push(Pending {
                    url: step.place.url.clone(),
                    allergy: next(version),
                    place: Some(slot),
                });
            }
            Latest::Another(update, version) if act != Act::Delete => {
                self.allergies.handled.push(segment);
                self.allergies
                    .adopted
                    .insert(key.clone(), (slot, next(version)));
                self.changed.push(Changed {
                    sequence: 0,
                    position,
                    update: *update,
                    why: Why::Allergy,
                    at,
                    key,
                });
            }
            Latest::Another(update, _) => {
                self.allergies.handled.push(segment);
                let composition = Some(update.binding.versioned_object_uid);
                self.word(Word::Touched, at, (key, composition));
            }
            // What is gone already needs no deletion.
            Latest::Gone if act == Act::Delete => {
                self.allergies.handled.push(segment);
                let gone = Allergy {
                    resource: None,
                    ..next(String::new())
                };
                self.allergies.put(slot, gone);
            }
            Latest::Gone => {
                self.allergies.handled.push(segment);
                self.word(Word::Touched, at, (key, None));
            }
        }
        Ok(())
    }

    /// Tells of each allergy that stands, came in a list (AL1) and is in the list
    /// of this message no more.
    fn left_out(
        &mut self,
        told: &[(&Place, Said)],
        held: &[Allergy],
        found: &[Found],
        at: Option<&jiff::Timestamp>,
    ) {
        let mut listed = told.iter().filter(|(place, _)| place.segment == "AL1");
        let Some((_, one)) = listed.next() else {
            return;
        };
        let is_doubtful = |found: &Found| matches!(found, Found::Several);
        if one.act == Err(Word::EveryOne) || found.iter().any(is_doubtful) {
            return;
        }
        for (index, known) in held.iter().enumerate() {
            let is_named = found
                .iter()
                .any(|one| matches!(one, Found::Held(at) | Found::Other(at) if *at == index));
            let is_later = at
                .zip(known.at.as_ref())
                .is_none_or(|(at, known)| at >= known);
            if let Some(resource) = known.resource.as_ref().filter(|_| {
                known.listed && known.sender == one.allergy.sender && !is_named && is_later
            }) {
                let shown = Location::segment("AL1", 1);
                self.word(Word::LeftOut, shown, (format!("allergy/{resource}"), None));
            }
        }
    }

    /// Passes over each allergy that is to be stored and whose allergen the mapping
    /// does not take, as one that says "none known", so it holds up nothing else of
    /// the message.
    async fn kept_out(
        &mut self,
        ingest: &Ingest<'_>,
        (bundle, unmapped, provenance): (
            &fhir_types::codec::Value,
            crate::facade::ingest::UnmappedEntries,
            &crate::facade::ingest::Provenance,
        ),
        told: &[(&Place, Said)],
        patient: &str,
    ) -> Result<(), Unsettled> {
        if self.allergies.pending.is_empty() {
            return Ok(());
        }
        let taken = ingest
            .taken(bundle, unmapped, provenance)
            .await
            .map_err(Unsettled::Upstream)?;
        for (place, one) in told {
            let is_pending = (self.allergies.pending.iter()).any(|one| one.url == place.url);
            if !is_pending || taken.holds_element(&place.url, "AllergyIntolerance.code") {
                continue;
            }
            self.allergies.pending.retain(|one| one.url != place.url);
            self.allergies.updates.remove(&place.position);
            let allergen = one.allergy.allergen.as_ref().map(ToString::to_string);
            let step = Step {
                place,
                said: one,
                key: format!("allergy/{patient}/{}", allergen.unwrap_or_default()),
            };
            self.aside(&step, Word::NotTaken);
        }
        Ok(())
    }
}
