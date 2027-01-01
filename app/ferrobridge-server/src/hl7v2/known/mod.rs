// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The documents, vaccinations and allergies of a message that the bridge stored
//! before.
//!
//! A sender sends a document or a vaccination again in a message of its own,
//! with a new MSH-10. What the record holds already is passed over. A letter
//! that comes again under its number once it is signed is a new version of the
//! one that stands. What comes with other content otherwise is not stored, and a
//! person is told of it, so nothing stands twice and nothing is overwritten
//! unseen. The rows are read before
//! the message is mapped to the record and written after it is committed. No
//! specification governs how a receiver finds something again: our own design.

pub(in crate::hl7v2) mod again;
pub(in crate::hl7v2) mod allergies;
mod allergy_apart;
mod allergy_held;
mod allergy_latest;
mod allergy_rows;
mod allergy_terms;
pub(super) mod allergy_words;
pub(super) mod answer;
pub(super) mod beside;
mod cancelled;
mod claimed;
mod document_since;
mod documents;
pub mod doses;
mod numbers;
mod one_letter;
pub mod open;
pub(in crate::hl7v2) mod underway;

use std::collections::{BTreeMap, BTreeSet};

use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::{Location, Message, Segment};
use fhir_types::codec::Value;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use serde::{Deserialize, Serialize};
use tokio::time::Instant;

use self::allergies::Place;
use self::allergy_rows::Rows;
use self::allergy_words::Word;
use self::beside::{Beside, Looked};
use self::cancelled::Cancelled;
use self::doses::{Doubt, Known, Said, Sign, judge};
use self::numbers::Numbers;
use self::open::{Changed, Open};
use self::underway::Of;
use crate::cdr::ids::EhrId;
use crate::facade::Facade;
use crate::facade::ingest::nodes::Correction;
use crate::facade::ingest::{
    Cause, Committed, Ingest, Ingested, Provenance, Refused, UnmappedEntries, Update,
};
use crate::facade::outcome::Issue;
use crate::hl7v2::correction::bundle::of_kind;
use crate::hl7v2::exchange::Run;
use crate::hl7v2::said::digest;
use crate::identity::FhirResourceId;
use crate::identity::claims::Claim;
use crate::identity::document::Document;
use crate::identity::placed::{self, Key, Record};
use crate::identity::store::StoreError;
use crate::identity::vaccination::{Dose, Vaccinations};

/// The R4 type a vaccination is mapped as.
const VACCINATION: &str = "Immunization";

/// The element of a `DocumentReference` its composition starts at.
const DOCUMENT_TIME: &str = "context.period.start";

/// What the digest of a patient's numbers is taken for, by which a message
/// claims the vaccinations of a patient the bridge may not know yet.
const PATIENT: &str = "placed.vaccinations.patient";

/// Why a message is refused for what the record holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// A document comes under the number of another one.
    DocumentNumber,
    /// The letter was cancelled by its sender, and this one says it again.
    DocumentCancelled,
    /// The letter is obsolete, and this one says that it is not.
    DocumentObsolete,
    /// The letter that stands comes from a newer message than the one that takes it back.
    DocumentNewer,
    /// The record of the patient holds no letter that the message cancels.
    DocumentUnfound,
    /// The letter that the message cancels stands in the record of another patient.
    DocumentOfAnother,
    /// The record of the patient holds more than one letter under the number.
    DocumentTwice,
    /// A vaccination comes under the order number of another one.
    VaccinationNumber,
    /// A vaccination has the vaccine, lot and time of one with other content.
    Vaccination,
    /// A vaccination has the order number, or the vaccine, lot and time, of one with
    /// other content that stands in the record of another person, where a merge that
    /// was undone left it.
    AwaitsMove,
    /// A vaccination has the order number, or the vaccine, lot and time, of one that stands
    /// in the record of its patient and is of another person since a merge was undone.
    OfAnother,
    /// A document has the number of one of which a person has to decide in whose record
    /// it belongs, since a merge was undone.
    DocumentWaits,
    /// A new version of a document leaves out the time the one that stands states.
    DocumentTime,
    /// An allergy stands with a change somebody else made. It refuses no message.
    Allergy,
    /// The message came before, and a part of it was not stored then.
    InPart,
    /// Another message about the same thing is being stored now.
    Busy,
    /// Another message about the same thing is in the CDR, and what the bridge
    /// keeps of it is not written.
    Unfinished,
}

/// A message, as its sender and the number it has there name it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sent {
    /// The sending application and facility of its route (MSH-3, MSH-4).
    pub sender: String,
    /// Its number (MSH-10).
    pub control: String,
}

/// A refusal of a message, at the field that shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// Why.
    pub why: Why,
    /// The field.
    pub at: Location,
    /// The earlier message it waits for, when that one is known.
    pub earlier: Option<Sent>,
    /// What the failures queue lists in place of the message.
    pub open: Vec<Open>,
}

impl Refusal {
    /// Returns the refusal for `why`, shown by the field `at`.
    pub(in crate::hl7v2) const fn new(why: Why, at: Location) -> Self {
        Self {
            why,
            at,
            earlier: None,
            open: Vec::new(),
        }
    }
}

/// Why it could not be settled what the record holds of a message.
#[derive(Debug)]
pub enum Unsettled {
    /// The identity map could not be read.
    State(StoreError),
    /// The identity source or the CDR refused.
    Upstream(Refused),
    /// The message is refused.
    Refused(Box<Refusal>),
}

impl From<StoreError> for Unsettled {
    fn from(error: StoreError) -> Self {
        Self::State(error)
    }
}

/// What a sender is told of something its message brings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Note {
    /// The record is without an allergy, or without its change: the message is answered `AE`.
    Missing {
        /// Why.
        word: Word,
        /// Its set id, when it has one.
        set_id: Option<u16>,
        /// Whether an earlier version of it stands.
        is_change: bool,
    },
    /// The document has no number, so nothing says whether it came before.
    Unnumbered,
    /// The message names no time for the document.
    UndatedDocument,
    /// The message names no time for the vaccination.
    Undated,
    /// The document names several people who wrote it, and has one author.
    AnotherWriter,
    /// Another person than the author signed the document.
    AnotherSigner,
    /// The document names a parent, which stays as it is.
    Parent,
    /// The number of the document names one of another patient too.
    OtherPatient,
    /// Somebody else changed the document since its sender last sent it.
    DocumentChanged,
    /// Nobody can tell whether somebody else changed the document since its sender last sent it.
    DocumentUnclear,
    /// It goes to the one letter that is left of several under its number.
    OneLeft,
    /// Somebody else changed the document that its sender cancels.
    CancelledChanged,
    /// Nobody can tell whether somebody else changed the document that its sender cancels.
    CancelledUnclear,
    /// It is stored although an earlier message may have brought it too.
    Beside,
    /// The first delivery of the message stored something that later messages did not
    /// know of.
    Unacknowledged,
    /// The first delivery of the message was stored without it.
    LeftOutBefore,
    /// The first delivery of the message stored one that says something else now.
    DiffersBefore,
    /// The first delivery of the message did not withdraw the visit.
    NotWithdrawn,
    /// The vaccination may be one the record holds.
    Unsure,
    /// Another vaccination of the same vaccine stands beside it, and one of the
    /// two names no day that tells them apart.
    UnsureDay,
    /// It names neither a day nor a number, and the record holds as many that say
    /// the same.
    Counted,
    /// The record holds a vaccination of the same vaccine and day, and one of the
    /// two is told from history.
    Told,
    /// The vaccination stands with other content and stays as it is.
    Changed(Why),
    /// The message says the vaccination twice, without an order number of its own.
    Twice,
    /// The vaccination stands in the record of another person, where a merge that
    /// was undone left it, until somebody moves it.
    Awaited,
    /// The vaccination may be one that stands in the record of another person, where a
    /// merge that was undone left it.
    UnsureAway,
    /// The vaccination may be one that stands in the record of its patient and is of
    /// another person since a merge was undone.
    UnsureOfAnother,
    /// The vaccinations of the message and of its Bundle do not pair, so none
    /// was held against the record.
    Unpaired,
    /// What is said of an allergy that is not stored, or of one that stands.
    Allergy(Word),
}

/// Something to remember once it is stored.
#[derive(Debug)]
struct New<R> {
    /// The `fullUrl` of its entry.
    url: String,
    /// The field that shows it.
    at: Location,
    /// What to remember.
    record: R,
    /// Why it may stand in the record twice, when it may.
    beside: Option<Beside>,
}

impl<R> New<R> {
    /// Returns where `ingested` stored it, and tells in `look_at` when it may stand twice.
    fn stored<'i>(&self, ingested: &'i Ingested, look_at: &mut Looked) -> Option<&'i Committed> {
        let one = ingested
            .committed()
            .find(|entry| entry.full_url == self.url)
            // The row says what stands, which is no longer this one.
            .filter(|entry| !ingested.is_written_since(entry))?;
        if let Some(beside) = &self.beside {
            look_at.push(beside.told(self.at.clone(), "", &one.version));
        }
        Some(one)
    }
}

/// What of a message the record holds already.
#[derive(Debug, Default)]
pub struct Settling<'f> {
    /// The entries of the documents and the vaccinations of the message.
    brought: BTreeSet<usize>,
    /// Those that are not stored: the record holds them, as they are or changed.
    passed: BTreeSet<usize>,
    /// The entry of a document that is the next version of one that stands.
    next: Option<(usize, Update)>,
    /// What was remembered of it, and the field it is shown by.
    followed: Option<(Document, Location)>,
    /// The vaccinations that stand with other content.
    changed: Vec<Changed>,
    /// The place of the RXA of each of them that the record does not say.
    unkept: BTreeSet<usize>,
    /// What a person has to look at.
    open: Vec<Open>,
    /// The document that is new, with what it is found by.
    document: Option<(Key, New<Document>)>,
    /// The document that stands and that the message cancels.
    cancelled: Option<Cancelled>,
    /// Whether the message cancels a document without its text, so that no entry brings it.
    is_bare: bool,
    /// The vaccinations that are new.
    doses: Vec<New<Dose>>,
    /// The numbers it brings for vaccinations that stand without one.
    numbers: Numbers,
    /// What the queue lists of each new vaccination that waited for a decision, by the
    /// `fullUrl` of its entry.
    waited: Vec<(String, String)>,
    /// What the queue lists of each vaccination while it waited for a decision, for those the
    /// record of the patient holds as their own now.
    decided: Vec<String>,
    /// What the message does to the allergies of its patient.
    allergies: Rows,
    /// What the sender is told.
    notes: Vec<(Location, Note)>,
    /// The names the allergies of the message are claimed by.
    names: BTreeSet<String>,
    /// The claims on the rows, so no other message changes them meanwhile.
    claims: Vec<Claim<'f>>,
}

/// A message, as it is held against the record.
#[derive(Debug, Clone, Copy)]
pub(in crate::hl7v2) struct About<'a> {
    /// The message.
    pub(in crate::hl7v2) message: &'a Message,
    /// What the maps wrote of it.
    pub(in crate::hl7v2) bundle: &'a Value,
    /// The zones its times are read in.
    pub(in crate::hl7v2) zones: &'a Zones<'a>,
    /// The sending application and facility of its route.
    pub(in crate::hl7v2) sender: (&'a str, &'a str),
    /// What it holds in every replica.
    pub(in crate::hl7v2) underway: &'a underway::Held,
    /// Until when it waits for other messages at most.
    pub(in crate::hl7v2) latest: Instant,
    /// The allergies it brings that a mapping takes.
    pub(in crate::hl7v2) allergies: &'a [Place],
    /// The rule for an entry no mapping takes.
    pub(in crate::hl7v2) unmapped: UnmappedEntries,
    /// What its compositions name as their origin.
    pub(in crate::hl7v2) provenance: &'a Provenance,
}

/// Settles what of the message `about` the record holds already, asking
/// `ingest` whose record it is.
///
/// A [`Run::Trial`] claims nothing and asks for no pseudonym.
///
/// # Errors
///
/// Returns [`Unsettled`] for a message its sender has to look at, and for a map
/// or an identity source that did not answer. Nothing is stored then.
pub(in crate::hl7v2) async fn settle<'f>(
    facade: &'f Facade,
    ingest: &Ingest<'_>,
    about: About<'_>,
    run: Run,
) -> Result<Settling<'f>, Unsettled> {
    let mut settling = Settling::default();
    settling.document(facade, ingest, about, run).await?;
    settling.vaccinations(facade, ingest, about, run).await?;
    Box::pin(settling.allergies(facade, ingest, about, run)).await?;
    Ok(settling)
}

/// The first `id` segment of `message`.
fn first<'m>(message: &'m Message, id: &str) -> Option<&'m Segment> {
    message.segments().iter().find(|segment| segment.id() == id)
}

/// Whether `refused` says that the identity source does not know the patient.
fn is_unknown(refused: &Refused) -> bool {
    matches!(
        refused.cause(),
        Some(Cause::PatientUnknown | Cause::DomainUnknown)
    )
}

/// Returns the EHRs of the patient `bundle` names, none for a patient without
/// one and more than one after a merge.
///
/// A patient the identity source does not know has none, and the ingest refuses
/// the message for it. A trial finds out itself why a patient has no record.
async fn ehrs_of(ingest: &Ingest<'_>, bundle: &Value, run: Run) -> Result<Vec<EhrId>, Unsettled> {
    let patients = of_kind(bundle, "Patient");
    let Some((_, _, patient)) = patients.first() else {
        return Ok(Vec::new());
    };
    let asked = match run {
        Run::Delivery => ingest.ehrs_of_patient(patient).await,
        Run::Trial => ingest.known_ehrs(patient).await,
    };
    match asked {
        Ok(ehrs) => Ok(ehrs),
        Err(refused) if run == Run::Trial || is_unknown(&refused) => Ok(Vec::new()),
        Err(refused) => Err(Unsettled::Upstream(refused)),
    }
}

/// Where a resource of an earlier message stands.
#[derive(Debug)]
enum Stands {
    /// In a record of the message's patient.
    Here(Box<Update>),
    /// In the record of another patient, in this container.
    Elsewhere(HierObjectId),
    /// Nowhere the identity map knows of.
    Nowhere,
}

/// Returns where the `kind` with the logical id `id` stands, for a patient
/// whose EHRs are `ehrs`, none for one without a record.
async fn stands(
    facade: &Facade,
    (kind, id): (&str, &str),
    ehrs: &[EhrId],
) -> Result<Stands, StoreError> {
    // NOTE: no specification governs this: our own design; a stored id that is none names
    // nothing, as one the map does not know.
    let Ok(id) = FhirResourceId::new(id) else {
        return Ok(Stands::Nowhere);
    };
    let Some(binding) = facade.store().binding_of(kind, &id).await? else {
        return Ok(Stands::Nowhere);
    };
    Ok(if ehrs.contains(&binding.ehr(&id)?) {
        Stands::Here(Box::new(Update::new(id, binding, None)))
    } else {
        Stands::Elsewhere(binding.container(&id)?)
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
    /// Returns what a letter does whose maps wrote `bundle` and that is stored already: nothing,
    /// whoever's record it stands in since.
    pub(in crate::hl7v2) fn of_stored_letter(bundle: &Value) -> Self {
        let letters = of_kind(bundle, documents::DOCUMENT).into_iter();
        let brought: BTreeSet<usize> = letters.map(|(position, _, _)| position).collect();
        Self {
            passed: brought.clone(),
            brought,
            ..Self::default()
        }
    }

    /// Holds each vaccination of the message against those the record of the
    /// patient has.
    async fn vaccinations(
        &mut self,
        facade: &'f Facade,
        ingest: &Ingest<'_>,
        About {
            message,
            bundle,
            sender,
            underway,
            latest,
            ..
        }: About<'_>,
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
        let mut claimed = BTreeSet::from([format!("{PATIENT}/{patient}")]);
        let until = (run, latest);
        self.claim((facade, underway), &claimed, until, &first_one)
            .await?;
        // Another sender can write the number otherwise, so the record is claimed too.
        underway.follow(Of::Vaccinations);
        // The message it waited for may have made the record of the patient.
        let ehrs = ehrs_of(ingest, bundle, run).await?;
        let keys: Vec<Key> = ehrs
            .iter()
            .map(|ehr| Key::of_ehr::<Vaccinations>(facade.store(), ehr))
            .collect();
        let of_ehrs = keys.iter().map(Key::claim).collect();
        self.claim((facade, underway), &of_ehrs, until, &first_one)
            .await?;
        let mut held = BTreeMap::new();
        for key in &keys {
            held.extend(standing(facade, key, &ehrs, &said).await?);
        }
        let away = left_away(facade, ingest, (bundle, run), (&ehrs, &said)).await?;
        let of_another = of_another(ingest, bundle, &mut held).await?;
        let (mut here, mut away) = (Standing::of(held), Standing::of(away));
        let of_another = Standing::of(of_another);
        for (one, entry) in said.iter().zip(&entries) {
            self.hold((one, &said), *entry, (&mut here, &of_another, &mut away));
        }
        for (new, key) in self
            .doses
            .iter()
            .flat_map(|new| keys.iter().map(move |key| (new, key)))
        {
            let waited = open::awaits_decision(key, &new.record);
            self.waited.push((new.url.clone(), waited));
        }
        claimed.extend(of_ehrs);
        let let_go = underway.let_go(&claimed);
        for new in &mut self.doses {
            let entry = entries.iter().find(|(_, url, _)| *url == new.url);
            new.beside = entry.and_then(|(_, _, resource)| Beside::those(&let_go, resource));
        }
        Ok(())
    }

    /// Holds `one` of the vaccinations of `message`, its `entry` in the Bundle, against
    /// those that stand in the records of the patient, `here`, those among them that are
    /// `of_another` person since a merge was undone, and those it left in the record of
    /// another person, `away`.
    fn hold(
        &mut self,
        (one, message): (&Said, &[Said]),
        (position, url, resource): (usize, &str, &Value),
        (here, of_another, away): (&mut Standing, &Standing, &mut Standing),
    ) {
        let rxa = Location::segment("RXA", one.sequence);
        let twice = doses::is_said_twice(one, message);
        // Under `9999` one that was not given is said once for each time somebody asked.
        if twice && !one.numbered && (one.dose.given || one.dose.number.is_none()) {
            self.notes.push((rxa.clone(), Note::Twice));
        }
        let judged = judge(&here.doses, one, message);
        if !matches!(judged, Ok(Known::New | Known::Unsure(_))) {
            // A person left the one that was found here, so nothing waits for a decision.
            let rows: BTreeSet<String> = (here.stood.values())
                .map(|stood| open::awaits_decision(&stood.key, &one.dose))
                .collect();
            self.decided.extend(rows);
        }
        let known = match judged {
            Ok(known) => known,
            Err(changed) => {
                if let Some(stood) = here.stood.get(&changed.immunization) {
                    self.passed.insert(position);
                    let change = Changed::here(one, position, &changed, stood);
                    self.changed.push(change);
                }
                return;
            }
        };
        if known == Known::Held || twice {
            self.passed.insert(position);
            self.numbers.take(here, one);
            if doses::is_counted(&one.dose) {
                self.notes.push((rxa.with_field(3), Note::Counted));
            }
            return;
        }
        let waits = match judge(&of_another.doses, one, message) {
            Ok(Known::New) => None,
            Ok(Known::Unsure(_)) => {
                self.notes.push((rxa.clone(), Note::UnsureOfAnother));
                None
            }
            Ok(Known::Held) => (of_another.stood.values())
                .find(|stood| stood.dose.content == one.dose.content)
                .map(|stood| (Sign::Dose, stood)),
            Err(changed) => {
                (of_another.stood.get(&changed.immunization)).map(|stood| (changed.why, stood))
            }
        };
        if let Some((sign, stood)) = waits {
            self.passed.insert(position);
            let change = Changed::of_another(one, position, sign, stood);
            self.changed.push(change);
            return;
        }
        match judge(&away.doses, one, message) {
            Ok(Known::New) => {}
            Ok(Known::Unsure(_)) => self.notes.push((rxa, Note::UnsureAway)),
            Ok(Known::Held) => {
                self.passed.insert(position);
                self.numbers.take(away, one);
                self.notes.push((rxa, Note::Awaited));
                return;
            }
            Err(changed) => {
                if let Some(stood) = away.stood.get(&changed.immunization) {
                    self.passed.insert(position);
                    let change = Changed::away(one, position, &changed, stood);
                    self.changed.push(change);
                }
                return;
            }
        }
        self.note_open(one, known, resource);
        self.doses.push(New {
            url: url.to_owned(),
            at: Location::segment("RXA", one.sequence).with_field(5),
            record: one.dose.clone(),
            beside: None,
        });
    }

    /// Notes what the message leaves open of `one`, which is stored: whether it is
    /// one the record holds, by `known`, and when it was given, by `resource`.
    fn note_open(&mut self, one: &Said, known: Known, resource: &Value) {
        if let Known::Unsure(doubt) = known {
            let rxa = Location::segment("RXA", one.sequence);
            self.notes.push(match doubt {
                Doubt::Day => (rxa.with_field(15), Note::Unsure),
                Doubt::Told => (rxa.with_field(9), Note::Told),
                Doubt::Number => (shown(one, Sign::Number), Note::Unsure),
                Doubt::Undated => (rxa.with_field(3), Note::UnsureDay),
            });
        }
        if resource.get("_occurrenceDateTime").is_some() {
            let at = Location::segment("RXA", one.sequence).with_field(3);
            self.notes.push((at, Note::Undated));
        }
    }

    /// Whether the record holds every document and vaccination of the message
    /// already.
    #[must_use]
    pub fn whole(&self) -> bool {
        (self.is_bare || !self.brought.is_empty()) && self.brought.is_subset(&self.passed)
    }

    /// Whether the record holds something of the message already.
    #[must_use]
    pub fn meets(&self) -> bool {
        self.is_bare
            || !self.passed.is_empty()
            || self.next.is_some()
            || !self.allergies.updates.is_empty()
    }

    /// Returns `ingest` passing over what the record holds already, and making the
    /// next version of a document that stands.
    #[must_use]
    pub fn apply_to<'i>(&self, ingest: Ingest<'i>) -> Ingest<'i> {
        let next = self.next.clone().into_iter();
        let ingest = self.allergies.apply_to(ingest);
        let ingest = match &self.cancelled {
            Some(letter) => letter.apply_to(ingest),
            None => ingest,
        };
        ingest.with_results(
            self.allergies.passing(&self.passed),
            next.chain(self.allergies.changing())
                .map(|(position, update)| (position, (update, Correction::default())))
                .collect(),
        )
    }

    /// Returns what the sender is told, each with its place in the message.
    #[must_use]
    pub fn notes(&self) -> &[(Location, Note)] {
        &self.notes
    }

    /// Returns the place of the RXA of each vaccination of which the record does
    /// not say what the message says.
    #[must_use]
    pub const fn unkept(&self) -> &BTreeSet<usize> {
        &self.unkept
    }

    /// Returns the refusal of a new version of a document that names no time,
    /// when it was `refused` for leaving out the one the version that stands states.
    #[must_use]
    pub fn without_its_time(&self, refused: &Refused) -> Option<Refusal> {
        let undated = |(_, note): &&(Location, Note)| *note == Note::UndatedDocument;
        let (at, _) = self.notes.iter().find(undated)?;
        self.next.as_ref()?;
        let mut places = refused.issues().iter().flat_map(Issue::locations);
        places
            .any(|place| place.ends_with(DOCUMENT_TIME))
            .then(|| Refusal::new(Why::DocumentTime, at.clone()))
    }

    /// Returns what a person has to look at.
    #[must_use]
    pub fn open(&self) -> &[Open] {
        &self.open
    }

    /// Lets go of the claims, for a message that waits: it is settled again
    /// after the wait.
    pub fn release(&mut self) {
        self.claims.clear();
    }

    /// Returns what the failures queue lists as not stored of the allergies and the
    /// vaccinations the record now holds, `ingested` being what the message stored.
    pub(in crate::hl7v2) fn settled(&self, ingested: Option<&Ingested>) -> Vec<String> {
        let mut settled = self.allergies.settled(ingested);
        let stored: BTreeSet<&str> = ingested
            .into_iter()
            .flat_map(Ingested::committed)
            .map(|one| one.full_url.as_str())
            .collect();
        let waited = self.waited.iter();
        let waited = waited.filter(|(url, _)| stored.contains(url.as_str()));
        settled.extend(waited.map(|(_, key)| key.clone()));
        settled.extend(self.decided.iter().cloned());
        settled
    }

    /// Remembers what a message that stores nothing changes: an allergy it deletes,
    /// and one of which the record says the same again. Tells in `look_at` what of it a
    /// person has to look at.
    ///
    /// Answers `false` when another replica changed one of the rows meanwhile.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when a row cannot be written.
    pub(in crate::hl7v2) async fn record_alone(
        &mut self,
        facade: &Facade,
        look_at: &mut Looked,
    ) -> Result<bool, StoreError> {
        std::mem::take(&mut self.allergies)
            .record(facade, None, look_at)
            .await
    }

    /// Remembers where `ingested` stored the documents, the vaccinations and the
    /// allergies of the message, and the numbers it brings for those that stand. Tells in
    /// `look_at` what of it a person has to look at.
    ///
    /// Answers `false` when another replica changed one of the rows meanwhile.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when a row cannot be read or written.
    pub(in crate::hl7v2) async fn record(
        self,
        facade: &Facade,
        ingested: &Ingested,
        look_at: &mut Looked,
    ) -> Result<bool, StoreError> {
        if !self.number(facade).await? {
            return Ok(false);
        }
        // The claims are held until the rows are written.
        let _claims = self.claims;
        let recorded = self
            .allergies
            .record(facade, Some(ingested), look_at)
            .await?;
        if !recorded {
            return Ok(false);
        }
        if let Some((key, new)) = self.document
            && let Some(one) = new.stored(ingested, look_at)
        {
            let document = Document {
                reference: one.id.as_str().to_owned(),
                version: Some(one.version.value().to_owned()),
                ..new.record
            };
            if !documents::remember(facade, &key, document).await? {
                return Ok(false);
            }
        }
        if let Some(letter) = self.cancelled
            && !letter.remember(facade).await?
        {
            return Ok(false);
        }
        let stored: Vec<Dose> = self
            .doses
            .into_iter()
            .filter_map(|new| {
                let one = new.stored(ingested, look_at)?;
                Some(Dose {
                    immunization: one.id.as_str().to_owned(),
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

/// Returns why a vaccination that is told by `sign` is not stored.
const fn why(sign: Sign) -> Why {
    match sign {
        Sign::Number => Why::VaccinationNumber,
        Sign::Dose => Why::Vaccination,
    }
}

/// Returns the field that shows the `sign` `one` is told by.
fn shown(one: &Said, sign: Sign) -> Location {
    let rxa = Location::segment("RXA", one.sequence);
    match sign {
        Sign::Number => one
            .order
            .map_or(rxa, |order| Location::segment("ORC", order).with_field(3)),
        Sign::Dose => rxa.with_field(5),
    }
}

/// A vaccination that stands.
#[derive(Debug)]
struct Stood {
    /// The key of its row.
    key: Key,
    /// What tells it from another.
    dose: Dose,
    /// Where it stands.
    update: Update,
}

/// The vaccinations a message is held against.
#[derive(Debug)]
struct Standing {
    /// Each by its logical id, as the rows have it.
    stood: BTreeMap<String, Stood>,
    /// What tells them apart, with the numbers the message brought so far.
    doses: Vec<Dose>,
}

impl Standing {
    /// Returns `stood` before the message brought a number.
    fn of(stood: BTreeMap<String, Stood>) -> Self {
        let doses = stood.values().map(|one| one.dose.clone()).collect();
        Self { stood, doses }
    }
}

/// Returns the vaccinations of the row `key` names that stand in `ehrs` and
/// share a number with one that is `said`, or its vaccine and what both name of
/// the day, by their logical ids.
async fn standing(
    facade: &Facade,
    key: &Key,
    ehrs: &[EhrId],
    said: &[Said],
) -> Result<BTreeMap<String, Stood>, StoreError> {
    let (_, held) = row::<Vaccinations>(facade, key).await?;
    let mut standing = BTreeMap::new();
    for dose in held.doses {
        let asked = said.iter().any(|one| {
            doses::may_be_of_one_day(&one.dose, &dose)
                || (one.dose.number.is_some() && one.dose.number == dose.number)
        });
        if asked
            && let Stands::Here(update) =
                stands(facade, (VACCINATION, &dose.immunization), ehrs).await?
        {
            let stood = Stood {
                key: key.clone(),
                dose,
                update: *update,
            };
            standing.insert(stood.dose.immunization.clone(), stood);
        }
    }
    Ok(standing)
}

/// Returns the vaccinations that came in under the number of the patient of
/// `bundle` and stand in none of their records `ehrs`, by their logical ids: a merge
/// that was undone left them in the record of another person.
async fn left_away(
    facade: &Facade,
    ingest: &Ingest<'_>,
    (bundle, run): (&Value, Run),
    (ehrs, said): (&[EhrId], &[Said]),
) -> Result<BTreeMap<String, Stood>, Unsettled> {
    let mut left = BTreeMap::new();
    for (ehr, containers) in away_from(ingest, (bundle, run), ehrs).await? {
        let key = Key::of_ehr::<Vaccinations>(facade.store(), &ehr);
        let held = standing(facade, &key, std::slice::from_ref(&ehr), said).await?;
        left.extend(
            held.into_iter()
                .filter(|(_, one)| containers.contains(&one.update.binding.versioned_object_uid)),
        );
    }
    Ok(left)
}

/// Takes out of `held`, which stand in the records of the patient of `bundle`, those that
/// are of another person since a merge was undone, and returns them by their logical ids.
///
/// Nobody moved them yet, so the patient's own vaccination is neither one of these nor a
/// correction of one.
async fn of_another(
    ingest: &Ingest<'_>,
    bundle: &Value,
    held: &mut BTreeMap<String, Stood>,
) -> Result<BTreeMap<String, Stood>, Unsettled> {
    let patients = of_kind(bundle, "Patient");
    let Some((_, _, patient)) = patients.first() else {
        return Ok(BTreeMap::new());
    };
    let container = |stood: &Stood| stood.update.binding.versioned_object_uid.clone();
    let containers = held.values().map(container).collect();
    let others = ingest.of_another(patient, containers).await;
    let others = others.map_err(Unsettled::Upstream)?;
    let all = std::mem::take(held);
    let (of_another, own) = all
        .into_iter()
        .partition(|(_, stood)| others.contains(&container(stood)));
    *held = own;
    Ok(of_another)
}

/// Returns the compositions that came in under the number of the patient of `bundle` and
/// stand in none of their records `ehrs`, by the record of another person that holds them:
/// a merge that was undone left them there.
async fn away_from(
    ingest: &Ingest<'_>,
    (bundle, run): (&Value, Run),
    ehrs: &[EhrId],
) -> Result<BTreeMap<EhrId, BTreeSet<String>>, Unsettled> {
    let mut away: BTreeMap<EhrId, BTreeSet<String>> = BTreeMap::new();
    let patients = of_kind(bundle, "Patient");
    let Some((_, _, patient)) = patients.first().filter(|_| run == Run::Delivery) else {
        return Ok(away);
    };
    let came = match ingest.came_under(patient).await {
        Ok(came) => came,
        Err(refused) if is_unknown(&refused) => Vec::new(),
        Err(refused) => return Err(Unsettled::Upstream(refused)),
    };
    for (ehr, container) in came {
        // NOTE: no specification governs this: our own design; a stored id that is none names no
        // record, as one the map does not know.
        let Ok(ehr) = EhrId::new(&ehr) else { continue };
        if !ehrs.contains(&ehr) {
            away.entry(ehr).or_default().insert(container);
        }
    }
    Ok(away)
}
