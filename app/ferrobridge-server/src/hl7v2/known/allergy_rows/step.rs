// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An allergy of a message, held against the record: what the sender, the row and the
//! failures queue know it by. No specification governs this: our own design.

use std::borrow::Cow;

use ferrobridge_hl7v2::parse::Location;
use ferrobridge_operator_api::failures::Says;

use crate::failures::words;
use crate::hl7v2::known::Note;
use crate::hl7v2::known::allergies::{Place, Said};
use crate::hl7v2::known::allergy_words::Word;
use crate::hl7v2::known::answer::OF_FIRST_DELIVERY;
use crate::hl7v2::known::beside::{Beside, LookAt};
use crate::hl7v2::known::open::Open;
use crate::identity::allergy::Allergy;
use crate::identity::placed::Digest;

/// The words that tell of an allergy kept out of the record for a reason that passes.
const UNSTORED: [Word; 4] = [
    Word::NoTemplate,
    Word::Refused,
    Word::RefusedAmongOthers,
    Word::Awaits,
];

/// The words that tell of a change that was not made to one that stands, each until the
/// record says what the message says.
const UNCHANGED: [Word; 2] = [Word::OtherRecord, Word::NotChanged];

/// What stands in the place of the record in what the queue knows an allergy by, for a patient
/// whose record is not known. No message closes such an entry.
pub(super) const NO_RECORD: &str = "no-record";

/// Of whom a message tells an allergy.
#[derive(Clone, Copy)]
pub(super) struct Whose<'a> {
    /// The sender, as a person reads it.
    pub(super) sender: (&'a str, &'a str),
    /// The digest of the patient number.
    pub(super) patient: &'a Digest,
    /// The digest of each record of the patient, the current one first.
    pub(super) records: &'a [Digest],
}

/// An allergy of a row, with its row and its place there.
pub(super) type InRow = (Allergy, (usize, usize));

/// An allergy of the message, held against the record.
#[derive(Debug, Clone)]
pub(in crate::hl7v2::known) struct Step {
    /// Its segment and the place of that among those of its id.
    pub(super) segment: (&'static str, usize),
    /// Its set id (AL1-1, IAM-1), as its sender numbers it.
    set_id: Option<u16>,
    /// The place of its entry.
    pub(super) position: usize,
    /// The `fullUrl` of its entry.
    pub(super) url: String,
    /// Its sender and the fields it states, as a person reads them.
    pub(super) fields: String,
    /// What the message says of it.
    pub(super) allergy: Allergy,
    /// The one of the row that it is, with its place: the one that stands, or the
    /// one its sender deleted.
    pub(super) known: Option<InRow>,
    /// The composition of the one that stands.
    pub(in crate::hl7v2::known) composition: Option<String>,
    /// What the queue knows a thing about it by.
    pub(super) key: String,
    /// What the queue knows it by while it is not stored, whatever stands of it. It names the
    /// record, since the number can be another patient's later.
    unstored: String,
    /// The same in each record of the patient, more than one after a merge.
    of_records: Vec<String>,
    /// Why it may stand in the record twice, when it may.
    pub(in crate::hl7v2::known) beside: Option<Beside>,
    /// The words a person said to be none whose number its sender uses for this one now.
    pub(super) replaced: Option<Allergy>,
    /// What the queue knows its words by, the same for every patient of the sender, where
    /// they, or the code beside them, may say that there is no allergy.
    in_words: Option<String>,
}

impl Step {
    /// Returns the allergy that `one` states at `place`, of the patient `whose` it is, with
    /// the one of the row that it is and the composition of that one.
    pub(super) fn of(
        (place, one): (&Place, &Said),
        whose: Whose<'_>,
        (known, composition): (Option<InRow>, Option<String>),
    ) -> Self {
        let Allergy {
            allergen, number, ..
        } = &one.allergy;
        let fields = (one.fields.iter()).map(|field| format!("{}-{field}", place.segment));
        let fields = fields.collect::<Vec<_>>().join(", ");
        let allergen = allergen.as_ref().or(number.as_ref());
        let allergen = allergen.map_or_default(ToString::to_string);
        let (sender, patient) = (whose.sender, whose.patient);
        let within = |record: &str| {
            let sender = &one.allergy.sender;
            format!("allergy/{sender}/{patient}/{record}/{allergen}")
        };
        let of_records = whose.records.iter();
        let of_records: Vec<_> = of_records.map(|one| within(&one.to_string())).collect();
        let unstored = of_records.first().cloned();
        let unstored = unstored.unwrap_or_else(|| within(NO_RECORD));
        // An answer holds for this patient and these words, also in a later version.
        let is_answered = (known.as_ref()).is_some_and(|(known, _)| {
            known.answered.is_some() && known.allergen == one.allergy.allergen
        });
        let in_words = (!place.is_known && !is_answered)
            .then(|| words::of_sender(&one.allergy.sender.to_string(), &allergen));
        let resource = known.as_ref();
        let resource = resource.and_then(|(known, _)| known.resource.as_deref());
        Self {
            segment: (place.segment, place.sequence),
            set_id: one.set_id,
            position: place.position,
            url: place.url.clone(),
            fields: format!("{}^{}: {fields}", sender.0, sender.1),
            key: resource.map_or_else(
                || unstored.clone(),
                |resource| format!("allergy/{resource}/{}", one.allergy.content),
            ),
            unstored,
            of_records,
            allergy: one.allergy.clone(),
            known,
            composition,
            beside: None,
            replaced: None,
            in_words,
        }
    }

    /// Returns what a person is asked of it once it is stored: whether its
    /// words name an allergen. The queue lists them once for the sender, since a site whose
    /// codes the terminology server does not know would fill it with every patient else. Whom
    /// the entry asks about is read from the allergies themselves.
    pub(super) fn asked_of(&self) -> Option<LookAt> {
        let key = self.in_words.clone()?;
        let (code, reason) = Word::InWords.told();
        Some(LookAt {
            at: Location::segment(self.segment.0, self.segment.1).with_field(3),
            note: Note::Allergy(Word::InWords),
            open: Open {
                key,
                code,
                reason: Cow::Owned(format!("{}: {reason}", self.fields)),
                composition: None,
            },
        })
    }

    /// Whether the message changes one that stands.
    pub(super) const fn changes(&self) -> bool {
        matches!(&self.known, Some((known, _)) if known.resource.is_some())
    }

    /// Returns what its sender is told for `word`.
    pub(in crate::hl7v2::known) const fn note(&self, word: Word) -> Note {
        if word.is_missing() {
            Note::Missing {
                word,
                set_id: self.set_id,
                is_change: self.changes(),
            }
        } else {
            Note::Allergy(word)
        }
    }

    /// Returns the field that shows the allergy of the entry `url`, what a person finds
    /// it at its sender by, what the queue knows it by while it is not stored, and what is
    /// told when the first delivery was stored without it, when this is that one.
    pub(in crate::hl7v2::known) fn shown_for(
        &self,
        url: &str,
    ) -> Option<(Location, &str, &str, Note)> {
        let at = Location::segment(self.segment.0, self.segment.1).with_field(3);
        let note = self.note(Word::LeftOutBefore);
        (self.url == url).then_some((at, self.fields.as_str(), self.unstored.as_str(), note))
    }

    /// Returns what the queue lists it under for `word`.
    pub(super) fn listed_by(&self, word: Word) -> String {
        let key = match word {
            Word::Unfinished => return self.unfinished(&self.unstored),
            word if UNSTORED.contains(&word) => &self.unstored,
            _ => &self.key,
        };
        format!("{key}/{}", word.told().0)
    }

    /// Returns what the queue lists it under in the record of `unstored` while an earlier message
    /// is not finished: that one says something older, so its allergy closes no entry of another
    /// content.
    fn unfinished(&self, unstored: &str) -> String {
        let (code, _) = Word::Unfinished.told();
        format!("{unstored}/{}/{code}", self.allergy.content)
    }

    /// Returns what the queue lists it under for each word that no longer holds once the
    /// record says what the message says: those of the records of this patient alone.
    pub(super) fn settled(&self) -> impl Iterator<Item = String> + '_ {
        let words = || UNSTORED.into_iter().chain(UNCHANGED);
        let stands = self.changes().then_some(&self.key).into_iter();
        let keys = stands.chain(&self.of_records);
        keys.flat_map(move |key| words().map(move |word| format!("{key}/{}", word.told().0)))
            .chain(self.of_records.iter().map(|one| self.unfinished(one)))
            .chain(
                self.of_records
                    .iter()
                    .flat_map(|one| OF_FIRST_DELIVERY.map(|(code, _)| format!("{one}/{code}"))),
            )
    }

    /// Returns what the row remembers once the record says what the message says,
    /// at `version`, `None` for one that is deleted.
    pub(super) fn next(&self, version: Option<String>) -> Allergy {
        let known = self.known.as_ref().map(|(known, _)| known);
        let resource = known.and_then(|known| known.resource.clone());
        let number = known.and_then(|known| known.number.clone());
        // A server that gives no answer now takes back nothing it said of the same allergen.
        let was_known =
            known.is_some_and(|known| known.is_known && known.allergen == self.allergy.allergen);
        let answered = known.filter(|known| known.allergen == self.allergy.allergen);
        let answered = answered.and_then(|known| known.answered);
        Allergy {
            resource: resource.filter(|_| version.is_some()),
            version,
            number: self.allergy.number.clone().or(number),
            is_known: self.allergy.is_known || was_known,
            answered: answered.filter(|one| *one == Says::NamesAnAllergen),
            ..self.allergy.clone()
        }
    }
}
