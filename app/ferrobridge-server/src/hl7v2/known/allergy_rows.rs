// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The allergies of a message, held against the record: what is new, what is a
//! new version, what is deleted, and what a person is told instead.
//!
//! An allergy never refuses the message it stands in, since that brings the
//! patient and the visit too. [`decide`] says what becomes of each one, and
//! [`Settling::end`] is the one place that does it: what is stored, what the row
//! remembers, what the sender is told and what the queue lists. The record is changed only where its latest version
//! is the one the bridge wrote, so what a clinician corrected stays as it is. No
//! specification governs this: our own design.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use ferrobridge_hl7v2::parse::Location;
use http::StatusCode;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;

use super::allergies::{ALLERGY, Act, Found, Place, Said, deleted, find, said};
use super::allergy_apart;
use super::allergy_held::{Against, Earlier, Patient};
use super::allergy_latest::{Latest, latest};
use super::allergy_words::Word;
use super::answer::OF_FIRST_DELIVERY;
use super::beside::{Beside, LookAt};
use super::open::{Changed, Open};
use super::{About, Note, Settling, Stands, Unsettled, digest, ehrs_of, first, row, stands};
use crate::cdr::ids::EhrId;
use crate::facade::Facade;
use crate::facade::ingest::{Cause, Committed, Ingest, Ingested, Refused, Update};
use crate::facade::status::is_no_answer;
use crate::hl7v2::exchange::Run;
use crate::hl7v2::times;
use crate::identity::allergy::{Allergies, Allergy};
use crate::identity::placed::{self, Digest, Key};
use crate::identity::store::StoreError;

/// What the digest of a patient's numbers is taken for, by which a message claims
/// the allergies of a patient the bridge may not know yet.
const PATIENT: &str = "placed.allergies.patient";

/// The words that tell of an allergy kept out of the record for a reason that passes.
const UNSTORED: [Word; 3] = [Word::NoTemplate, Word::Refused, Word::Awaits];

/// The words that tell of a change that was not made to one that stands, each until the
/// record says what the message says.
const UNCHANGED: [Word; 2] = [Word::OtherRecord, Word::NotChanged];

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

/// An allergy of a row, with its row and its place there.
type InRow = (Allergy, (usize, usize));

/// An allergy of the message, held against the record.
#[derive(Debug, Clone)]
pub(super) struct Step {
    /// Its segment and the place of that among those of its id.
    segment: (&'static str, usize),
    /// The place of its entry.
    position: usize,
    /// The `fullUrl` of its entry.
    url: String,
    /// Its sender and the fields it states, as a person reads them.
    fields: String,
    /// What the message says of it.
    allergy: Allergy,
    /// The one of the row that it is, with its place: the one that stands, or the
    /// one its sender deleted.
    known: Option<InRow>,
    /// The composition of the one that stands.
    pub(super) composition: Option<String>,
    /// What the queue knows a thing about it by.
    key: String,
    /// What the queue knows it by while it is not stored, whatever stands of it.
    unstored: String,
    /// The same of what the message says of it alone. An earlier message that is not
    /// finished says something older, so its allergy closes no entry of another content.
    said: String,
    /// Why it may stand in the record twice, when it may.
    beside: Option<Beside>,
    /// What the queue knows its words by, the same for every patient of the sender, where
    /// they, or the code beside them, may say that there is no allergy.
    in_words: Option<String>,
}

impl Step {
    /// Returns the allergy that `one` states at `place`, of the `patient` of `sender`, with
    /// the one of the row that it is and the composition of that one.
    fn of(
        (place, one): (&Place, &Said),
        (sender, patient): ((&str, &str), &Digest),
        (known, composition): (Option<InRow>, Option<String>),
    ) -> Self {
        let Allergy {
            allergen, number, ..
        } = &one.allergy;
        let fields = (one.fields.iter()).map(|field| format!("{}-{field}", place.segment));
        let fields = fields.collect::<Vec<_>>().join(", ");
        let allergen = allergen.as_ref().or(number.as_ref());
        let allergen = allergen.map_or_default(ToString::to_string);
        let unstored = format!("allergy/{}/{patient}/{allergen}", one.allergy.sender);
        let in_words = (!place.is_known).then(|| {
            let code = Word::InWords.told().0;
            format!("allergy/{}/{allergen}/{code}", one.allergy.sender)
        });
        let resource = known.as_ref();
        let resource = resource.and_then(|(known, _)| known.resource.as_deref());
        Self {
            segment: (place.segment, place.sequence),
            position: place.position,
            url: place.url.clone(),
            fields: format!("{}^{}: {fields}", sender.0, sender.1),
            key: resource.map_or_else(
                || unstored.clone(),
                |resource| format!("allergy/{resource}/{}", one.allergy.content),
            ),
            said: format!("{unstored}/{}", one.allergy.content),
            unstored,
            allergy: one.allergy.clone(),
            known,
            composition,
            beside: None,
            in_words,
        }
    }

    /// Returns what a person is asked of it once it is stored as `version`: whether its
    /// words name an allergen. The queue lists them once for the sender, since a site whose
    /// codes the terminology server does not know would fill it with every patient else, and
    /// the history of the entry names the composition of each.
    fn asked_of(&self, version: &ObjectVersionId) -> Option<LookAt> {
        let key = self.in_words.clone()?;
        let (code, reason) = Word::InWords.told();
        let composition = version.versioned_object_id().value().to_owned();
        Some(LookAt {
            at: Location::segment(self.segment.0, self.segment.1).with_field(3),
            note: Note::Allergy(Word::InWords),
            open: Open {
                key,
                code,
                reason: Cow::Owned(format!(
                    "{}: {reason}. It stands in the composition {composition}",
                    self.fields
                )),
                composition: Some(composition),
            },
        })
    }

    /// Returns the field that shows the allergy of the entry `url`, what a person finds
    /// it at its sender by, and what the queue knows it by while it is not stored, when
    /// this is that one.
    pub(super) fn shown_for(&self, url: &str) -> Option<(Location, &str, &str)> {
        let at = Location::segment(self.segment.0, self.segment.1).with_field(3);
        (self.url == url).then_some((at, self.fields.as_str(), self.unstored.as_str()))
    }

    /// Returns what the queue lists it under for `word`.
    fn listed_by(&self, word: Word) -> String {
        let key = match word {
            Word::Unfinished => &self.said,
            word if UNSTORED.contains(&word) => &self.unstored,
            _ => &self.key,
        };
        format!("{key}/{}", word.told().0)
    }

    /// Returns what the queue lists it under for each word that no longer holds once the
    /// record says what the message says.
    fn settled(&self) -> impl Iterator<Item = String> + '_ {
        let words = UNSTORED.into_iter().chain(UNCHANGED);
        let keys = [&self.unstored, &self.key];
        words
            .flat_map(move |word| keys.map(|key| format!("{key}/{}", word.told().0)))
            .chain([self.listed_by(Word::Unfinished)])
            .chain(OF_FIRST_DELIVERY.map(|(code, _)| format!("{}/{code}", self.unstored)))
    }

    /// Returns what the row remembers once the record says what the message says,
    /// at `version`, `None` for one that is deleted.
    fn next(&self, version: Option<String>) -> Allergy {
        let known = self.known.as_ref().map(|(known, _)| known);
        let resource = known.and_then(|known| known.resource.clone());
        let number = known.and_then(|known| known.number.clone());
        Allergy {
            resource: resource.filter(|_| version.is_some()),
            version,
            number: self.allergy.number.clone().or(number),
            ..self.allergy.clone()
        }
    }
}

/// What becomes of an allergy of the message.
pub(super) enum Fate {
    /// It is stored: a new one, or the next version of the one that stands.
    Stored(Option<Box<Update>>),
    /// The one that stands says it already.
    Held,
    /// It asks for nothing.
    Nothing,
    /// The one that stands is deleted, by the removal unless it is gone already.
    Deleted(Option<Removal>),
    /// Nothing changes, and a person is told.
    Told(Word),
    /// Somebody else changed the one that stands, now at this version: it is
    /// compared with the message.
    Compared(Box<Update>, String),
}

/// A composition that is deleted.
#[derive(Debug, Clone)]
pub(super) struct Removal {
    /// Its EHR.
    pub(super) ehr_id: EhrId,
    /// Its container.
    container: HierObjectId,
    /// The version it has to stand at.
    version: String,
}

impl Removal {
    /// Returns its container.
    pub(super) const fn container(&self) -> &HierObjectId {
        &self.container
    }
}

/// What a message does to the allergies of its patient.
#[derive(Debug, Default)]
pub(super) struct Rows {
    /// The rows of the patient's EHRs.
    ehrs: Vec<Kept>,
    /// The allergies that are stored.
    pub(super) pending: Vec<Step>,
    /// The entries that make a new version of one that stands.
    pub(super) updates: BTreeMap<usize, Update>,
    /// The compositions that are deleted, each with the allergy that says so.
    pub(super) removals: Vec<(Step, Removal)>,
    /// What a changed allergy is remembered as once the record says the same, by
    /// what the queue knows it by.
    adopted: BTreeMap<String, ((usize, usize), Allergy)>,
    /// What the queue may list those under that the record already holds as stated.
    held: Vec<String>,
    /// The segments the answer names already or that ask for nothing more.
    pub(super) handled: Vec<(String, usize)>,
}

impl Rows {
    /// Returns the entries that make a new version of one that stands.
    pub(super) const fn updates(&self) -> &BTreeMap<usize, Update> {
        &self.updates
    }

    /// Returns `ingest` deleting what the message deletes.
    pub(super) fn apply_to<'i>(&self, ingest: Ingest<'i>) -> Ingest<'i> {
        self.removals.iter().fold(ingest, |ingest, (_, one)| {
            ingest
                .with_withdrawals(one.ehr_id.clone(), vec![one.container.clone()])
                .withdrawn_at([one.version.clone()])
        })
    }

    /// Returns what the queue lists as not stored, for want of the template or by the
    /// refusal of the CDR, of the allergies the record now holds as the message states
    /// them, `ingested` being what it stored.
    pub(super) fn settled(&self, ingested: Option<&Ingested>) -> Vec<String> {
        let is_stored = |step: &&Step| {
            let mut stored = ingested.into_iter().flat_map(Ingested::committed);
            stored.any(|one| one.full_url == step.url)
        };
        let stored = self.pending.iter().filter(is_stored);
        let stored = stored.flat_map(Step::settled);
        self.held.iter().cloned().chain(stored).collect()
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
            row.changed |= *slot != allergy;
            *slot = allergy;
        }
    }

    /// Writes the rows as the message leaves them, `ingested` being what it stored, and
    /// tells in `look_at` what a person has to look at of those.
    ///
    /// Answers `false` when another replica changed one of them meanwhile.
    pub(super) async fn record(
        mut self,
        facade: &Facade,
        ingested: Option<&Ingested>,
        look_at: &mut Vec<LookAt>,
    ) -> Result<bool, StoreError> {
        // Those the message was held against.
        let met: BTreeSet<String> = (self.ehrs.iter())
            .flat_map(|row| &row.held.allergies)
            .filter_map(|one| one.resource.clone())
            .collect();
        let mut fresh: Vec<(Allergy, Step, &Committed)> = Vec::new();
        for pending in std::mem::take(&mut self.pending) {
            let committed = ingested.and_then(|ingested| {
                (ingested.committed()).find(|committed| committed.full_url == pending.url)
            });
            let Some(committed) = committed else {
                continue;
            };
            look_at.extend(pending.asked_of(&committed.version));
            let allergy = Allergy {
                resource: Some(committed.id.as_str().to_owned()),
                ..pending.next(Some(committed.version.value().to_owned()))
            };
            match &pending.known {
                Some((known, place)) if known.resource.is_some() => self.put(*place, allergy),
                _ => fresh.push((allergy, pending, committed)),
            }
        }
        if let Some(ingested) = ingested.filter(|_| !fresh.is_empty()) {
            let key = Key::of_ehr::<Allergies>(facade.store(), ingested.ehr_id());
            // The row is read again unless the message changes it too: another message may
            // have added an allergy meanwhile, also one this message did not wait for.
            self.ehrs.retain(|row| row.changed || row.key != key);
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
                    .retain(|one| fresh.iter().all(|(new, _, _)| new.resource != one.resource));
                for (new, step, committed) in &fresh {
                    let is_unmet = |one: &Allergy| {
                        (one.resource.as_ref()).is_some_and(|resource| !met.contains(resource))
                    };
                    let mut others = row.held.allergies.iter();
                    let is_another = others.any(|one| is_unmet(one) && one.may_be(new));
                    let another = is_another.then_some(Beside::Another);
                    if let Some(beside) = step.beside.clone().or(another) {
                        let at = Location::segment(step.segment.0, step.segment.1);
                        let who = format!("{}: ", step.fields);
                        look_at.push(beside.told(at.with_field(3), &who, &committed.version));
                    }
                }
                let fresh = fresh.into_iter().map(|(new, _, _)| new);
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

/// Whether the message that says `one` is older than the last about `known`.
fn is_late(one: &Allergy, known: &Allergy) -> bool {
    one.at.zip(known.at).is_some_and(|(one, known)| one < known)
}

/// Returns what becomes of the allergy of `step`, which is the `found` one of the
/// record and of which the message says `act`. The one that stands does so as
/// `latest` says.
///
/// # Errors
///
/// Returns the refusal of an identity map that names no place in the CDR.
fn decide(
    step: &Step,
    (act, found): (Result<Act, Word>, Found),
    latest: Option<Latest>,
) -> Result<Fate, Unsettled> {
    let act = match act {
        Ok(act) => act,
        Err(word) => return Ok(Fate::Told(word)),
    };
    let known = step.known.as_ref().map(|(known, _)| known);
    let is_late = known.is_some_and(|known| is_late(&step.allergy, known));
    let is_same = matches!(found, Found::Held(_));
    let latest = match (found, latest) {
        (Found::Twice, _) => return Ok(Fate::Nothing),
        (Found::Contradicted, _) => return Ok(Fate::Told(Word::Contradicted)),
        (Found::Several, _) => return Ok(Fate::Told(Word::Unclear)),
        (Found::New, _) | (_, None) => {
            return Ok(match act {
                Act::State | Act::Same if is_late => Fate::Told(Word::Late),
                Act::State | Act::Same => Fate::Stored(None),
                Act::Update => Fate::Told(Word::UnknownUpdate),
                Act::Delete if known.is_some() => Fate::Nothing,
                Act::Delete => Fate::Told(Word::UnknownDelete),
            });
        }
        (Found::Held(_) | Found::Other(_), Some(latest)) => latest,
    };
    if is_late && (act == Act::Delete || !is_same) {
        return Ok(Fate::Told(Word::Late));
    }
    Ok(match latest {
        Latest::Ours(update, version) if act == Act::Delete => Fate::Deleted(Some(Removal {
            ehr_id: update.binding.ehr(&update.id)?,
            container: update.binding.container(&update.id)?,
            version,
        })),
        Latest::Ours(..) if is_same => Fate::Held,
        // An AL1 has no field for the status, the number and the reporter it would take away.
        Latest::Ours(..) if step.allergy.listed && known.is_some_and(|known| known.by_change) => {
            Fate::Told(Word::ListDiffers)
        }
        Latest::Ours(..) if act == Act::Same => Fate::Told(Word::NotTheSame),
        Latest::Ours(update, _) => Fate::Stored(Some(update)),
        Latest::Another(update, version) if act != Act::Delete => Fate::Compared(update, version),
        // What is gone already needs no deletion.
        Latest::Gone if act == Act::Delete => Fate::Deleted(None),
        Latest::Another(..) | Latest::Gone => Fate::Told(Word::Touched),
    })
}

impl<'f> Settling<'f> {
    /// Does what becomes of the allergy of `step`: what is stored, what the row
    /// remembers, what the sender is told and what a person finds in the queue.
    fn end(&mut self, step: Step, fate: Fate) {
        let Step {
            segment: (id, sequence),
            position,
            ..
        } = step;
        if let Fate::Stored(update) = fate {
            if let Some(update) = update {
                self.allergies.updates.insert(position, *update);
            }
            self.allergies.pending.push(step);
            return;
        }
        self.passed.insert(position);
        if !matches!(fate, Fate::Held) {
            let segment = (id.to_owned(), sequence);
            self.allergies.handled.push(segment);
        }
        if matches!(fate, Fate::Held) {
            self.allergies.held.extend(step.settled());
        }
        if let Some((known, place)) = &step.known {
            let row = match &fate {
                Fate::Held | Fate::Nothing | Fate::Told(Word::ListDiffers) => {
                    Some(known.stated(&step.allergy))
                }
                Fate::Deleted(_) => Some(step.next(None)),
                _ => None,
            };
            if let Some(row) = row {
                self.allergies.put(*place, row);
            }
        }
        let at = Location::segment(id, sequence);
        match fate {
            Fate::Deleted(removal) => {
                let removal = removal.map(|removal| (step, removal));
                self.allergies.removals.extend(removal);
            }
            Fate::Told(word) => {
                let (code, reason) = word.told();
                self.notes
                    .push((at.with_field(word.field()), Note::Allergy(word)));
                self.open.push(Open {
                    key: step.listed_by(word),
                    code,
                    reason: Cow::Owned(format!("{}: {reason}", step.fields)),
                    composition: step.composition,
                });
            }
            Fate::Compared(update, version) => {
                if let Some((_, place)) = step.known {
                    let adopted = (place, step.next(Some(version)));
                    self.allergies.adopted.insert(step.key.clone(), adopted);
                }
                let reason = format!("{}: {}", step.fields, Word::Touched.told().1);
                let shown = (at.with_field(3), reason);
                let changed = Changed::allergy(position, *update, step.key, shown);
                self.changed.push(changed);
            }
            Fate::Stored(_) | Fate::Held | Fate::Nothing => {}
        }
    }

    /// Passes over each allergy that was to be stored and `is_kept_out`, and tells
    /// `word` of it.
    fn turn_away(&mut self, word: Word, is_kept_out: impl Fn(&Step) -> bool) {
        let pending = std::mem::take(&mut self.allergies.pending);
        let (out, stored) = pending.into_iter().partition(|step| is_kept_out(step));
        self.allergies.pending = stored;
        for step in out {
            self.allergies.updates.remove(&step.position);
            self.end(step, Fate::Told(word));
        }
    }

    /// Passes over each changed and each deleted allergy of whose EHR and container
    /// `is_kept_out` holds, tells `word` of it, and answers whether there was one.
    pub(super) fn turn_away_changes(
        &mut self,
        word: Word,
        is_kept_out: impl Fn(&str, &str) -> bool,
    ) -> bool {
        let updates = self.allergies.updates.iter();
        let changed: BTreeSet<usize> = updates
            .filter(|(_, update)| {
                let binding = &update.binding;
                is_kept_out(&binding.ehr_id, &binding.versioned_object_uid)
            })
            .map(|(position, _)| *position)
            .collect();
        self.turn_away(word, |step| changed.contains(&step.position));
        let removals = std::mem::take(&mut self.allergies.removals);
        let (out, made): (Vec<_>, Vec<_>) = removals.into_iter().partition(|(_, removal)| {
            is_kept_out(removal.ehr_id.as_str(), removal.container.value())
        });
        self.allergies.removals = made;
        let is_any = !(changed.is_empty() && out.is_empty());
        for (step, _) in out {
            if let Some((known, place)) = step.known.clone() {
                self.allergies.put(place, known);
            }
            self.end(step, Fate::Told(word));
        }
        is_any
    }

    /// Passes over the allergies of a message for which it was `refused`, so that the
    /// rest is stored where the fault is theirs: every one that is stored where the CDR
    /// refuses the content, and else each that changes one that stands. Answers whether
    /// there was one.
    pub(in crate::hl7v2) fn without_allergies(&mut self, refused: &Refused) -> bool {
        const OF_CONTENT: [StatusCode; 2] =
            [StatusCode::BAD_REQUEST, StatusCode::UNPROCESSABLE_ENTITY];
        let is_of_content = (refused.upstream()).is_some_and(|one| OF_CONTENT.contains(&one));
        if is_of_content && !self.allergies.pending.is_empty() {
            self.turn_away(Word::Refused, |_| true);
            return true;
        }
        // Somebody wrote what stands meanwhile, or a message cannot replace what it holds.
        let is_of_change = matches!(
            refused.cause(),
            None | Some(Cause::WrittenSince | Cause::BeingWritten)
        ) && !is_no_answer(refused.upstream().unwrap_or(refused.status()));
        is_of_change && self.turn_away_changes(Word::NotChanged, |_, _| true)
    }

    /// Returns the segments the answer names already or that ask for nothing more.
    pub(in crate::hl7v2) fn handled(&self) -> &[(String, usize)] {
        &self.allergies.handled
    }

    /// Deletes through `ingest` what the message deletes, for one that stores
    /// nothing else, and answers whether one was deleted.
    ///
    /// # Errors
    ///
    /// Returns the CDR's refusal.
    pub(in crate::hl7v2) async fn delete(&self, ingest: &Ingest<'_>) -> Result<bool, Refused> {
        let mut is_gone = false;
        for (_, one) in &self.allergies.removals {
            let container = std::slice::from_ref(&one.container);
            let withdrawn = ingest.withdraw(&one.ehr_id, container).await;
            let withdrawn = withdrawn.map_err(|refused| {
                if is_gone {
                    refused.after_a_part()
                } else {
                    refused
                }
            })?;
            is_gone |= withdrawn.contribution.is_some();
        }
        Ok(is_gone)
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
            underway,
            latest: until,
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
        let name = format!("{PATIENT}/{patient}");
        let claimed: BTreeSet<String> = [name.clone()]
            .into_iter()
            .chain(keys.iter().map(Key::claim))
            .collect();
        let shown = Location::segment(first_place.segment, first_place.sequence);
        self.claim_here(facade, claimed, (run, until), &shown)
            .await?;
        let named: Vec<&Said> = told.iter().map(|(_, one)| one).collect();
        let of_patient = Patient {
            name: &name,
            ehrs: &ehrs,
            keys: &keys,
        };
        let against = self.against((facade, underway), of_patient, &named, (run, until));
        let Against {
            held,
            at_row,
            found,
            mut earlier,
        } = Box::pin(against).await?;
        let left = if found.contains(&Found::New) {
            allergy_apart::left_away(facade, ingest, (bundle, run), &ehrs).await?
        } else {
            Vec::new()
        };
        let away = find(&left, &named);
        for (index, (((place, one), found), away)) in
            (told.iter().zip(&found).zip(&away)).enumerate()
        {
            let earlier = earlier.remove(&index);
            let index = match *found {
                Found::Held(index) | Found::Other(index) => Some(index),
                Found::New => deleted(&held, &one.allergy),
                Found::Several | Found::Twice | Found::Contradicted => None,
            };
            let known = index.and_then(|index| held.get(index).zip(at_row.get(index)));
            let latest = match known.filter(|(known, _)| known.resource.is_some()) {
                Some((known, _)) => Some(latest(facade, ingest, known, &ehrs).await?),
                None => None,
            };
            let known = known.map(|(known, place)| (known.clone(), *place));
            let composition = latest.as_ref().and_then(Latest::composition);
            let said_of = (sender, &patient);
            let mut step = Step::of((place, one), said_of, (known, composition));
            let fate = decide(&step, (one.act, *found), latest)?;
            let is_away = *found == Found::New && *away != Found::New;
            let fate = allergy_apart::unless_undecided(ingest, &step, (fate, is_away)).await?;
            let fate = match (fate, earlier) {
                (Fate::Stored(None), Some(Earlier::Unfinished)) => Fate::Told(Word::Unfinished),
                (Fate::Stored(None), Some(Earlier::Beside(beside))) => {
                    step.beside = Some(beside);
                    Fate::Stored(None)
                }
                (fate, _) => fate,
            };
            self.end(step, fate);
        }
        self.left_out(facade, (&told, &ehrs), sender, &held, &found)
            .await?;
        self.kept_out(ingest, (bundle, unmapped, provenance)).await
    }

    /// Reads the allergies of the rows `keys` name, in place of what was read before, and
    /// returns them with the row and the place each has.
    pub(super) async fn standing_allergies(
        &mut self,
        facade: &Facade,
        keys: &[Key],
    ) -> Result<(Vec<Allergy>, Vec<(usize, usize)>), StoreError> {
        let (mut held, mut places) = (Vec::new(), Vec::new());
        self.allergies.ehrs.clear();
        for key in keys {
            let (after, record) = row::<Allergies>(facade, key).await?;
            for (index, one) in record.allergies.iter().enumerate() {
                held.push(one.clone());
                places.push((self.allergies.ehrs.len(), index));
            }
            self.allergies.ehrs.push(Kept {
                key: key.clone(),
                after,
                held: record,
                changed: false,
            });
        }
        Ok((held, places))
    }

    /// Tells of each allergy that stands, came in a list (AL1) and is in the list
    /// of this message no more.
    async fn left_out(
        &mut self,
        facade: &Facade,
        (told, ehrs): (&[(&Place, Said)], &[EhrId]),
        sender: (&str, &str),
        held: &[Allergy],
        found: &[Found],
    ) -> Result<(), Unsettled> {
        let mut listed = told.iter().filter(|(place, _)| place.segment == "AL1");
        let Some((_, one)) = listed.next() else {
            return Ok(());
        };
        let is_doubtful = |found: &Found| matches!(found, Found::Several | Found::Contradicted);
        if one.act == Err(Word::EveryOne) || found.iter().any(is_doubtful) {
            return Ok(());
        }
        for (index, known) in held.iter().enumerate() {
            let is_named = found
                .iter()
                .any(|one| matches!(one, Found::Held(at) | Found::Other(at) if *at == index));
            let is_later = !is_late(&one.allergy, known);
            if let Some(resource) = known.resource.as_ref().filter(|_| {
                known.listed && known.sender == one.allergy.sender && !is_named && is_later
            }) {
                let composition = match stands(facade, (ALLERGY, resource), ehrs).await? {
                    Stands::Here(update) => Some(update.binding.versioned_object_uid),
                    Stands::Elsewhere(_) | Stands::Nowhere => None,
                };
                let (code, reason) = Word::LeftOut.told();
                let shown = Location::segment("AL1", 1);
                self.notes.push((shown, Note::Allergy(Word::LeftOut)));
                self.open.push(Open {
                    key: format!("allergy/{resource}/{code}"),
                    code,
                    reason: Cow::Owned(format!("{}^{}: {reason}", sender.0, sender.1)),
                    composition,
                });
            }
        }
        Ok(())
    }

    /// Passes over each allergy that is to be stored and cannot be, so it holds up
    /// nothing else of the message: all of them where the CDR does not serve their
    /// template, and one whose allergen the mapping does not take, as one that says
    /// "none known".
    async fn kept_out(
        &mut self,
        ingest: &Ingest<'_>,
        (bundle, unmapped, provenance): (
            &fhir_types::codec::Value,
            crate::facade::ingest::UnmappedEntries,
            &crate::facade::ingest::Provenance,
        ),
    ) -> Result<(), Unsettled> {
        if self.allergies.pending.is_empty() {
            return Ok(());
        }
        match ingest.taken(bundle, unmapped, provenance).await {
            Ok(taken) => self.turn_away(Word::NotTaken, |step| {
                !taken.holds_element(&step.url, "AllergyIntolerance.code")
            }),
            Err(refused) if refused.cause() == Some(Cause::TemplateHeld) => {
                self.turn_away(Word::NoTemplate, |_| true);
            }
            Err(refused) => return Err(Unsettled::Upstream(refused)),
        }
        Ok(())
    }
}
