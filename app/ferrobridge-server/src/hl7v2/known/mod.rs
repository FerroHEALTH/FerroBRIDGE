// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The documents and vaccinations of a message that the bridge stored before.
//!
//! A sender sends a document or a vaccination again in a message of its own,
//! with a new MSH-10. What the record holds already is passed over, and what
//! comes under a known number with other content refuses the message, so
//! nothing stands twice and nothing is overwritten. The rows are read before
//! the message is mapped to the record and written after it is committed. No
//! specification governs how a receiver finds something again: our own design.

pub(super) mod answer;
pub mod doses;

use std::collections::BTreeSet;

use ferrobridge_hl7v2::parse::{Location, Message, Segment};
use fhir_types::codec::Value;

use self::doses::{Known, Refusal as NotTaken, Said, judge, shares_its_number};
use crate::cdr::ids::EhrId;
use crate::facade::Facade;
use crate::facade::ingest::{Cause, Ingest, Ingested, Refused};
use crate::hl7v2::correction::bundle::of_kind;
use crate::hl7v2::exchange::Run;
use crate::hl7v2::said::{digest, named, number};
use crate::identity::FhirResourceId;
use crate::identity::claims::Claim;
use crate::identity::document::{Document, Documents};
use crate::identity::placed::{self, Key, Record};
use crate::identity::store::StoreError;
use crate::identity::vaccination::{Dose, Vaccinations};

/// The R4 type a document is mapped as.
const DOCUMENT: &str = "DocumentReference";

/// The R4 type a vaccination is mapped as.
const VACCINATION: &str = "Immunization";

/// The header of a document.
const TXA: &str = "TXA";

/// The unique document number in it.
const NUMBER: usize = 12;

/// The number of its parent document.
const PARENT: usize = 13;

/// What the digest of all a message says of a document is taken for.
const CONTENT: &str = "placed.document.content";

/// What the digest of a patient's numbers is taken for, by which a message
/// claims the vaccinations of a patient the bridge may not know yet.
const PATIENT: &str = "placed.vaccinations.patient";

/// Why a message is refused for what the record holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// A document comes under the number of another one.
    DocumentNumber,
    /// A vaccination comes under the order number of another one.
    VaccinationNumber,
    /// A vaccination has the vaccine, lot and time of one with other content.
    Vaccination,
    /// Another message about the same thing is being stored now.
    Busy,
}

/// A refusal of a message, at the field that shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// Why.
    pub why: Why,
    /// The field.
    pub at: Location,
}

/// Why it could not be settled what the record holds of a message.
#[derive(Debug)]
pub enum Unsettled {
    /// The identity map could not be read.
    State(StoreError),
    /// The identity source or the CDR refused.
    Upstream(Refused),
    /// The message is refused.
    Refused(Refusal),
}

impl From<StoreError> for Unsettled {
    fn from(error: StoreError) -> Self {
        Self::State(error)
    }
}

/// What a sender is told of something its message brings, which is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Note {
    /// The document has no number, so nothing says whether it came before.
    Unnumbered,
    /// The document names a parent, which stays as it is.
    Parent,
    /// The vaccination may be one the record holds.
    Unsure,
    /// The vaccinations of the message and of its Bundle do not pair, so none
    /// was held against the record.
    Unpaired,
}

/// A document to remember once it is stored.
#[derive(Debug)]
struct New<R> {
    /// The `fullUrl` of its entry.
    url: String,
    /// What to remember.
    record: R,
}

/// What of a message the record holds already.
#[derive(Debug, Default)]
pub struct Settling<'f> {
    /// The entries of the documents and the vaccinations of the message.
    brought: BTreeSet<usize>,
    /// Those the record holds.
    passed: BTreeSet<usize>,
    /// The document that is new, with what it is found by.
    document: Option<(Key, New<Document>)>,
    /// The vaccinations that are new.
    doses: Vec<New<Dose>>,
    /// What the sender is told.
    notes: Vec<(Location, Note)>,
    /// The claims on the rows, so no other message changes them meanwhile.
    claims: Vec<Claim<'f>>,
}

/// Settles what of `message`, whose maps wrote `bundle`, the record holds
/// already, asking `ingest` whose record it is.
///
/// `sender` is the sending application and facility of the message's route. A
/// [`Run::Trial`] claims nothing and asks for no pseudonym.
///
/// # Errors
///
/// Returns [`Unsettled`] for a message its sender has to look at, and for a map
/// or an identity source that did not answer. Nothing is stored then.
pub(in crate::hl7v2) async fn settle<'f>(
    facade: &'f Facade,
    ingest: &Ingest<'_>,
    (message, bundle): (&Message, &Value),
    (sender, run): ((&str, &str), Run),
) -> Result<Settling<'f>, Unsettled> {
    let mut settling = Settling::default();
    let about = (message, bundle, sender);
    settling.document(facade, ingest, about, run).await?;
    settling.vaccinations(facade, ingest, about, run).await?;
    Ok(settling)
}

/// The first `id` segment of `message`.
fn first<'m>(message: &'m Message, id: &str) -> Option<&'m Segment> {
    message.segments().iter().find(|segment| segment.id() == id)
}

/// Returns all `message` says of its document, but the number of the document
/// and the counters of its segments.
fn content(message: &Message) -> impl Iterator<Item = String> + '_ {
    message
        .segments()
        .iter()
        .filter(|segment| ["TXA", "OBX", "NTE"].contains(&segment.id()))
        .flat_map(|segment| {
            named(segment).filter(|(position, _)| {
                *position != 1 && !(segment.id() == TXA && *position == NUMBER)
            })
        })
        .map(|(_, text)| text)
}

/// Returns the EHR of the patient `bundle` names, `None` for a patient without
/// one.
///
/// A patient the identity source does not know has none, and the ingest refuses
/// the message for it. A trial finds out itself why a patient has no record.
async fn ehr_of(ingest: &Ingest<'_>, bundle: &Value, run: Run) -> Result<Option<EhrId>, Unsettled> {
    let patients = of_kind(bundle, "Patient");
    let Some((_, _, patient)) = patients.first() else {
        return Ok(None);
    };
    let asked = match run {
        Run::Delivery => ingest.ehr_of_patient(patient).await,
        Run::Trial => ingest.known_ehr(patient).await,
    };
    match asked {
        Ok(ehr) => Ok(ehr),
        Err(refused)
            if run == Run::Trial
                || matches!(
                    refused.cause(),
                    Some(Cause::PatientUnknown | Cause::DomainUnknown)
                ) =>
        {
            Ok(None)
        }
        Err(refused) => Err(Unsettled::Upstream(refused)),
    }
}

/// Whether the `kind` with the logical id `id` stands in the EHR `ehr`, as far
/// as the identity map knows.
async fn stands(
    facade: &Facade,
    (kind, id): (&str, &str),
    ehr: &EhrId,
) -> Result<bool, StoreError> {
    // NOTE: no specification governs this: our own design; a stored id that is none names
    // nothing, as one the map does not know.
    let Ok(id) = FhirResourceId::new(id) else {
        return Ok(false);
    };
    let binding = facade.store().binding_of(kind, &id).await?;
    Ok(match binding {
        Some(binding) => binding.ehr(&id)? == *ehr,
        None => false,
    })
}

/// Returns the row `key` names, with its revision, an empty one when there is
/// none.
async fn row<R: Record + Default>(
    facade: &Facade,
    key: &Key,
) -> Result<(Option<i64>, R), StoreError> {
    let held = placed::read::<R>(facade.store(), key).await?;
    Ok(held.map_or_else(
        || (None, R::default()),
        |held| (Some(held.revision), held.record),
    ))
}

impl<'f> Settling<'f> {
    /// Claims `names` for the message, unless it is only tried.
    fn claim(
        &mut self,
        facade: &'f Facade,
        (names, run): (impl IntoIterator<Item = String>, Run),
        at: &Location,
    ) -> Result<(), Unsettled> {
        if run == Run::Trial {
            return Ok(());
        }
        let claim = facade.claims().claim(names).map_err(|_held| {
            Unsettled::Refused(Refusal {
                why: Why::Busy,
                at: at.clone(),
            })
        })?;
        self.claims.push(claim);
        Ok(())
    }

    /// Holds the document of the message against the one stored under its
    /// number for the same patient.
    async fn document(
        &mut self,
        facade: &'f Facade,
        ingest: &Ingest<'_>,
        (message, bundle, sender): (&Message, &Value, (&str, &str)),
        run: Run,
    ) -> Result<(), Unsettled> {
        let entries = of_kind(bundle, DOCUMENT);
        let (Some(header), Some((position, url, _))) = (first(message, TXA), entries.first())
        else {
            return Ok(());
        };
        self.brought.insert(*position);
        if named(header).any(|(field, _)| field == PARENT) {
            let at = Location::segment(TXA, 1).with_field(PARENT);
            self.notes.push((at, Note::Parent));
        }
        let at = Location::segment(TXA, 1).with_field(NUMBER);
        let Some((issuer, number)) = number(header, NUMBER, sender) else {
            self.notes.push((at, Note::Unnumbered));
            return Ok(());
        };
        let key = Key::of::<Documents>(facade.store(), issuer, number);
        self.claim(facade, ([key.claim()], run), &at)?;
        let content = digest(facade.store(), CONTENT, content(message));
        let (_, held) = row::<Documents>(facade, &key).await?;
        if !held.documents.is_empty()
            && let Some(ehr) = ehr_of(ingest, bundle, run).await?
        {
            let mut under_it = false;
            for document in &held.documents {
                if !stands(facade, (DOCUMENT, &document.reference), &ehr).await? {
                    continue;
                }
                if document.content == content {
                    self.passed.insert(*position);
                    return Ok(());
                }
                under_it = true;
            }
            if under_it {
                let why = Why::DocumentNumber;
                return Err(Unsettled::Refused(Refusal { why, at }));
            }
        }
        let record = Document {
            reference: String::new(),
            content,
        };
        let url = (*url).to_owned();
        self.document = Some((key, New { url, record }));
        Ok(())
    }

    /// Holds each vaccination of the message against those the record of the
    /// patient has.
    async fn vaccinations(
        &mut self,
        facade: &'f Facade,
        ingest: &Ingest<'_>,
        (message, bundle, sender): (&Message, &Value, (&str, &str)),
        run: Run,
    ) -> Result<(), Unsettled> {
        let entries = of_kind(bundle, VACCINATION);
        let said = doses::doses(message, sender, facade.store());
        if entries.is_empty() || said.is_empty() {
            return Ok(());
        }
        self.brought
            .extend(entries.iter().map(|(position, _, _)| *position));
        let first_one = Location::segment("RXA", 1);
        if entries.len() != said.len() {
            self.notes.push((first_one, Note::Unpaired));
            return Ok(());
        }
        let said: Vec<Said> = said
            .into_iter()
            .zip(&entries)
            .map(|(one, (_, _, resource))| one.told_by(resource))
            .collect();
        let patient = first(message, "PID").and_then(|segment| segment.field(3));
        let patient = digest(
            facade.store(),
            PATIENT,
            patient.map(ferrobridge_hl7v2::parse::Field::written),
        );
        let ehr = ehr_of(ingest, bundle, run).await?;
        let key = ehr
            .as_ref()
            .map(|ehr| Key::of_ehr::<Vaccinations>(facade.store(), ehr));
        let claimed = [format!("{PATIENT}/{patient}")]
            .into_iter()
            .chain(key.as_ref().map(Key::claim));
        self.claim(facade, (claimed, run), &first_one)?;
        let held = match (&key, &ehr) {
            (Some(key), Some(ehr)) => standing(facade, key, ehr, &said).await?,
            _ => Vec::new(),
        };
        for (one, (position, url, _)) in said.iter().zip(&entries) {
            let twice = self.doses.iter().any(|new| {
                new.record.number == one.dose.number && new.record.content == one.dose.content
            });
            let known = judge(&held, (&one.dose, shares_its_number(one, &said)))
                .map_err(|refusal| Unsettled::Refused(refused(one, refusal)))?;
            if known == Known::Held || twice {
                self.passed.insert(*position);
                continue;
            }
            if known == Known::Unsure {
                let at = Location::segment("RXA", one.sequence).with_field(15);
                self.notes.push((at, Note::Unsure));
            }
            self.doses.push(New {
                url: (*url).to_owned(),
                record: one.dose.clone(),
            });
        }
        Ok(())
    }

    /// Whether the record holds every document and vaccination of the message
    /// already.
    #[must_use]
    pub fn whole(&self) -> bool {
        !self.brought.is_empty() && self.brought.is_subset(&self.passed)
    }

    /// Whether the record holds something of the message already.
    #[must_use]
    pub fn meets(&self) -> bool {
        !self.passed.is_empty()
    }

    /// Returns `ingest` passing over what the record holds already.
    #[must_use]
    pub fn apply_to<'i>(&self, ingest: Ingest<'i>) -> Ingest<'i> {
        ingest.with_settled(self.passed.clone())
    }

    /// Returns what the sender is told, each with its place in the message.
    #[must_use]
    pub fn notes(&self) -> &[(Location, Note)] {
        &self.notes
    }

    /// Lets go of the claims, for a message that waits: it is settled again
    /// after the wait.
    pub fn release(&mut self) {
        self.claims.clear();
    }

    /// Remembers where `ingested` stored the documents and the vaccinations of
    /// the message.
    ///
    /// Answers `false` when another replica changed one of the rows meanwhile.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when a row cannot be read or written.
    pub async fn record(self, facade: &Facade, ingested: &Ingested) -> Result<bool, StoreError> {
        // The claims are held until the rows are written.
        let _claims = self.claims;
        let id_of = |url: &str| {
            let entry = ingested.committed().find(|entry| entry.full_url == url)?;
            Some(entry.id.as_str().to_owned())
        };
        if let Some((key, new)) = self.document
            && let Some(id) = id_of(&new.url)
        {
            let (after, mut held) = row::<Documents>(facade, &key).await?;
            held.documents.retain(|document| document.reference != id);
            held.documents.push(Document {
                reference: id,
                ..new.record
            });
            if !placed::write(facade.store(), &key, &held, after).await? {
                return Ok(false);
            }
        }
        let stored: Vec<Dose> = self
            .doses
            .into_iter()
            .filter_map(|new| {
                let immunization = id_of(&new.url)?;
                Some(Dose {
                    immunization,
                    ..new.record
                })
            })
            .collect();
        if stored.is_empty() {
            return Ok(true);
        }
        let key = Key::of_ehr::<Vaccinations>(facade.store(), ingested.ehr_id());
        let (after, mut held) = row::<Vaccinations>(facade, &key).await?;
        held.doses.retain(|dose| {
            stored
                .iter()
                .all(|new| new.immunization != dose.immunization)
        });
        held.doses.extend(stored);
        placed::write(facade.store(), &key, &held, after).await
    }
}

/// Returns the refusal of `one` for `why`, at the field that shows it.
fn refused(one: &Said, why: NotTaken) -> Refusal {
    let rxa = Location::segment("RXA", one.sequence);
    match why {
        NotTaken::Number => Refusal {
            why: Why::VaccinationNumber,
            at: one
                .order
                .map_or(rxa, |order| Location::segment("ORC", order).with_field(3)),
        },
        NotTaken::Dose => Refusal {
            why: Why::Vaccination,
            at: rxa.with_field(5),
        },
    }
}

/// Returns the vaccinations of the row `key` names that stand in `ehr` and
/// share a number or a day with one that is `said`.
async fn standing(
    facade: &Facade,
    key: &Key,
    ehr: &EhrId,
    said: &[Said],
) -> Result<Vec<Dose>, StoreError> {
    let (_, held) = row::<Vaccinations>(facade, key).await?;
    let mut standing = Vec::new();
    for dose in held.doses {
        let asked = said.iter().any(|one| {
            one.dose.day == dose.day
                || (one.dose.number.is_some() && one.dose.number == dose.number)
        });
        if asked && stands(facade, (VACCINATION, &dose.immunization), ehr).await? {
            standing.push(dose);
        }
    }
    Ok(standing)
}
