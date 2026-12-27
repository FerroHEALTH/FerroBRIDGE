// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a message says of the allergies of its patient, and which of those the
//! record holds each one is.
//!
//! "The AL1 segment is used to support Snapshot mode update", so it repeats every
//! allergy each time, and the IAM says by its action code what becomes of one
//! (HL7 v2.5.1 §3.4.7, §2.10.4). An allergy is told from another by its unique
//! identifier (IAM-7, §3.4.7.7), or by its allergen, which "uniquely identifies a
//! particular allergen" (§3.4.6.3) and is the surrogate of that identifier. Both
//! are read within one sender and one patient. No specification governs what a
//! receiver does where the two leave a doubt: our own design is to tell it.

use std::collections::{BTreeMap, BTreeSet};

use ferrobridge_hl7v2::map::carried::Carried;
use ferrobridge_hl7v2::parse::{Field, Message, Segment};
use fhir_types::codec::Value;
use fhirconnect::engine::origin::OriginalContent;

use crate::hl7v2::beside::{FORMALISM, written};
use crate::hl7v2::correction::bundle::of_kind;
use crate::hl7v2::said::{component, digest, named, number};
use crate::identity::allergy::{Allergies, Allergy};
use crate::identity::placed::{Digest, Key};
use crate::identity::store::Store;

/// The R4 type an allergy is mapped as.
pub(super) const ALLERGY: &str = "AllergyIntolerance";

/// What the digest of a sender is taken for.
const SENDER: &str = "placed.allergy.sender";

/// What the digest of an allergen is taken for.
const ALLERGEN: &str = "placed.allergy.allergen";

/// What the digest of all a message says of an allergy is taken for.
const CONTENT: &str = "placed.allergy.content";

/// The position of the severity in an AL1 and an IAM.
const SEVERITY: usize = 4;

/// The position of the reactions in an AL1 and an IAM.
const REACTION: usize = 5;

/// The position of the action code in an IAM.
const ACTION: usize = 6;

/// The position of the reason of the action in an IAM.
const REASON: usize = 8;

/// The position of the clinical status in an IAM.
const STATUS: usize = 17;

/// What a person or a sender is told of an allergy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Word {
    /// The list no longer has an allergy that stands.
    LeftOut,
    /// The message asks to delete every allergy.
    EveryOne,
    /// It names no allergen.
    Nameless,
    /// It has no action code this receiver knows.
    NoAction,
    /// Nothing tells whether its words name an allergen or say that there is none.
    Undecided,
    /// The mapping stores no allergen of it.
    NotTaken,
    /// The sender calls it erroneous.
    Erroneous,
    /// It changes one the record does not hold.
    UnknownUpdate,
    /// It deletes one the record does not hold.
    UnknownDelete,
    /// Several that stand could be the one that is meant.
    Unclear,
    /// A later message said something else of it.
    Late,
    /// Somebody else changed or removed the one that stands.
    Touched,
}

impl Word {
    /// Returns the reason code and what is told.
    #[must_use]
    pub const fn told(self) -> (&'static str, &'static str) {
        match self {
            Self::LeftOut => (
                "allergy-left-out",
                "the record holds an allergy this sender stated before and this list leaves out: it stays in the record, so ask the sender whether it still holds, and correct the record by hand if it does not",
            ),
            Self::EveryOne => (
                "allergies-deleted",
                "this asks to delete every allergy sent before: nothing is deleted, so look which of them still hold, and correct the record by hand",
            ),
            Self::Nameless => (
                "allergy-without-allergen",
                "this allergy is not stored: it names no allergen",
            ),
            Self::NoAction => (
                "allergy-action-unknown",
                "this allergy is not stored: the action code (IAM-6) is not A, D, U or X, so nothing says what becomes of it",
            ),
            Self::Undecided => (
                "allergy-in-words",
                "this allergy is not stored: its allergen is in words or in a code of the sender's own, and without a severity or a reaction nothing shows that it is no statement such as 'no known allergies': send the code of a published coding system, the severity or the reaction",
            ),
            Self::NotTaken => (
                "allergy-not-taken",
                "this is not stored as an allergy: its code says that there is no allergy or that nothing is known of one, or the mapping has no place for it",
            ),
            Self::Erroneous => (
                "allergy-erroneous",
                "the sender calls this allergy erroneous (IAM-17): it is not stored, and one that stands is unchanged, so correct the record by hand",
            ),
            Self::UnknownUpdate => (
                "allergy-update-unknown",
                "this changes an allergy (IAM-6 U) this receiver never got: it is not stored, so ask the sender to add it (IAM-6 A)",
            ),
            Self::UnknownDelete => (
                "allergy-delete-unknown",
                "this deletes an allergy (IAM-6 D) this receiver never got from this sender: nothing is deleted",
            ),
            Self::Unclear => (
                "allergy-unclear",
                "this allergy is not stored, and the ones of the same allergen that stand are unchanged: nothing tells which of them it changes, so look at them by hand",
            ),
            Self::Late => (
                "allergy-late",
                "this is older than what a later message said of the same allergy, so it is not stored and the record is unchanged",
            ),
            Self::Touched => (
                "allergy-changed-in-record",
                "this allergy was changed or removed in the record since this sender's message was stored: the record is unchanged, so look which of the two holds",
            ),
        }
    }
}

/// An allergy a message brings, with its place in the message and the Bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::hl7v2) struct Place {
    /// `AL1` or `IAM`.
    pub(super) segment: &'static str,
    /// The place of the segment among those of its id, from one.
    pub(super) sequence: usize,
    /// The place of its entry.
    pub(super) position: usize,
    /// The `fullUrl` of its entry.
    pub(super) url: String,
    /// The segment as it was sent.
    text: String,
}

/// Returns the allergies of `message` that a mapping takes, by the elements its
/// fields were `carried` to, and writes in the note of each what the published
/// maps have no element for: the severity and the clinical status, as sent.
///
/// An entry that claims no profile goes to no mapping and is left out.
// NOTE: HL7 v2-to-FHIR, segment-al1-to-allergyintolerance: AL1-4 is a criticality or the severity
// of the reaction, which no field says, and no published map takes table 0438 (IAM-17).
pub(in crate::hl7v2) fn brought(
    message: &Message,
    carried: &[Carried],
    bundle: &mut Value,
) -> Vec<Place> {
    let entries: BTreeMap<String, usize> = of_kind(bundle, ALLERGY)
        .into_iter()
        .filter(|(_, _, resource)| resource.get("meta").is_some())
        .map(|(position, url, _)| (url.to_owned(), position))
        .collect();
    if entries.is_empty() {
        return Vec::new();
    }
    let separator = message.delimiters().field;
    let mut found = Vec::new();
    for (segment, sequence, sent) in stated(message) {
        let of_it = carried
            .iter()
            .filter(|one| one.segment == segment && one.sequence == sequence)
            .find_map(|one| entries.get_key_value(&*one.full_url));
        let Some((url, position)) = of_it else {
            continue;
        };
        quote(bundle, *position, (segment, sent));
        found.push(Place {
            segment,
            sequence,
            position: *position,
            url: url.clone(),
            text: written(sent, separator),
        });
    }
    found
}

/// Returns the segments of each of `places` as the original content of its
/// composition.
pub(in crate::hl7v2) fn contents(
    places: &[Place],
) -> impl Iterator<Item = (usize, OriginalContent)> + '_ {
    places.iter().map(|place| {
        let content = OriginalContent {
            text: place.text.clone(),
            formalism: String::from(FORMALISM),
        };
        (place.position, content)
    })
}

/// Returns each AL1 and IAM of `message` with its place among those of its id.
fn stated(message: &Message) -> impl Iterator<Item = (&'static str, usize, &Segment)> {
    let of = |id: &'static str| {
        let segments = message.segments().iter();
        (1_usize..)
            .zip(segments.filter(move |segment| segment.id() == id))
            .map(move |(sequence, segment)| (id, sequence, segment))
    };
    of("AL1").chain(of("IAM"))
}

/// Writes what `sent` says of its severity and its clinical status in the note of
/// the resource at `position`, and takes away the status the maps write from a
/// code that is none of FHIR's.
fn quote(bundle: &mut Value, position: usize, (id, sent): (&str, &Segment)) {
    let Value::Object(document) = bundle else {
        return;
    };
    let Some(Value::Array(entries)) = document.get_mut("entry") else {
        return;
    };
    let Some(Value::Object(entry)) = entries.get_mut(position) else {
        return;
    };
    let Some(Value::Object(resource)) = entry.get_mut("resource") else {
        return;
    };
    let mut quoted = Vec::new();
    let mut say = |name: &str, field: usize| {
        let parts: Vec<&str> = [1, 2]
            .into_iter()
            .filter_map(|part| component(sent, field, part))
            .filter(|part| *part != "\"\"")
            .collect();
        if !parts.is_empty() {
            quoted.push(format!(
                "{name} as sent ({id}-{field}): {}",
                parts.join(", ")
            ));
        }
    };
    say("Severity", SEVERITY);
    if id == "IAM" {
        say("Clinical status", STATUS);
        resource.remove("clinicalStatus");
    }
    if quoted.is_empty() {
        return;
    }
    let text = Value::String(quoted.join(". "));
    let note = Value::Object(BTreeMap::from([(String::from("text"), text)]));
    let notes = resource
        .entry(String::from("note"))
        .or_insert_with(|| Value::Array(Vec::new()));
    if let Value::Array(notes) = notes {
        notes.push(note);
    }
}

/// What a message does with an allergy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Act {
    /// It states it, in a list (AL1) or as an addition (IAM-6 `A`).
    State,
    /// It changes one (`U`).
    Update,
    /// It deletes one (`D`).
    Delete,
    /// It says that nothing changed (`X`).
    Same,
}

/// What a message says of one allergy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Said {
    /// What it does, or why nothing can be done.
    pub(super) act: Result<Act, Word>,
    /// What tells it from another, with nothing of where it is stored.
    pub(super) allergy: Allergy,
}

/// Returns what `message` says of the allergy at `place`, `None` when the message
/// has no such segment. `sender` is the sending application and facility as the
/// route names them, and `store` takes the digests.
pub(super) fn said(
    message: &Message,
    place: &Place,
    sender: (&str, &str),
    store: &dyn Store,
) -> Option<Said> {
    let (_, _, segment) = stated(message)
        .find(|(id, sequence, _)| *id == place.segment && *sequence == place.sequence)?;
    let is_change = place.segment == "IAM";
    let allergen = segment.field(3).filter(|field| field.is_valued());
    let number = is_change
        .then(|| number(segment, 7, sender))
        .flatten()
        .map(|(issuer, number)| Digest::of(Key::of::<Allergies>(store, issuer, number).digest()));
    let passed_over: &[usize] = if is_change {
        &[1, ACTION, REASON]
    } else {
        &[1]
    };
    let content = named(segment)
        .filter(|(position, _)| !passed_over.contains(position))
        // The name of the segment is none of the allergy's.
        .map(|(position, text)| {
            let (_, value) = text.split_once('=').unwrap_or_default();
            format!("{position}={value}")
        });
    let allergy = Allergy {
        resource: None,
        version: None,
        sender: digest(store, SENDER, [sender.0, sender.1]),
        number,
        allergen: allergen.map(|field| digest(store, ALLERGEN, [field.written()])),
        content: digest(store, CONTENT, content),
        at: None,
        listed: !is_change,
    };
    let is_nothing = |field: Option<&Field>| field.is_some_and(|field| field.written() == "\"\"");
    let act = if !is_change && is_nothing(segment.field(3)) {
        Err(Word::EveryOne)
    } else {
        action(segment, is_change).and_then(|act| {
            if allergy.allergen.is_none() && (act != Act::Delete || allergy.number.is_none()) {
                Err(Word::Nameless)
            } else if act == Act::Delete {
                Ok(act)
            } else if is_change && component(segment, STATUS, 1) == Some("E") {
                Err(Word::Erroneous)
            } else if is_an_allergen(segment) {
                Ok(act)
            } else {
                Err(Word::Undecided)
            }
        })
    };
    Some(Said { act, allergy })
}

/// Returns what `segment` does with its allergy.
// NOTE: HL7 v2.5.1 table 0323: A add or insert, D delete, U update, X no change.
fn action(segment: &Segment, is_change: bool) -> Result<Act, Word> {
    if !is_change {
        return Ok(Act::State);
    }
    match component(segment, ACTION, 1) {
        Some("A") => Ok(Act::State),
        Some("U") => Ok(Act::Update),
        Some("D") => Ok(Act::Delete),
        Some("X") => Ok(Act::Same),
        _ => Err(Word::NoAction),
    }
}

/// Whether `segment` shows that its allergen is one.
///
/// A code of a published system is judged by the mapping, which refuses each that
/// says "none known". Words and a code of the sender's own can say the same, and
/// nobody can look them up. One that has a severity or a reaction says that there
/// is an allergy.
// NOTE: HL7 v2.5.1 table 0396: `L` and `99zzz` are local general codes; table 0128: `U` unknown.
fn is_an_allergen(segment: &Segment) -> bool {
    let published = |code: usize, system: usize| {
        component(segment, 3, code).is_some_and(|code| code != "\"\"")
            && component(segment, 3, system)
                .is_some_and(|system| system != "L" && !system.starts_with("99"))
    };
    let stated = |field: usize| segment.field(field).is_some_and(Field::is_valued);
    published(1, 3)
        || published(4, 6)
        || (stated(REACTION) && component(segment, REACTION, 1) != Some("\"\""))
        || component(segment, SEVERITY, 1).is_some_and(|code| !matches!(code, "U" | "\"\""))
}

/// Which allergy of the record a message means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Found {
    /// None.
    New,
    /// The one at this place, and it says the same.
    Held(usize),
    /// The one at this place, and it says something else.
    Other(usize),
    /// Nothing tells which.
    Several,
    /// The one another segment of the message means, in the same words.
    Twice,
}

/// Whether an allergy of the message is one of the record.
type Rule<'r> = &'r dyn Fn(&Allergy, &Allergy) -> bool;

/// Returns for each of `said`, the allergies of one message, which of `held` it
/// is. Only one that stands and that the same sender stated is.
///
/// | It is the one of the record that | when |
/// |---|---|
/// | has its number | always |
/// | has its allergen and says the same | no two numbers tell them apart |
/// | has its allergen | the record and the message have no second one left |
pub(super) fn find(held: &[Allergy], said: &[&Allergy]) -> Vec<Found> {
    let mut found: Vec<Option<Found>> = vec![None; said.len()];
    let mut met: BTreeSet<usize> = BTreeSet::new();
    let is_mine =
        |one: &Allergy, held: &Allergy| held.resource.is_some() && held.sender == one.sender;
    let is_apart = |one: &Allergy, held: &Allergy| one.number.is_some() && held.number.is_some();
    let is_of_it = |one: &Allergy, held: &Allergy| {
        is_mine(one, held) && one.allergen.is_some() && one.allergen == held.allergen
    };
    for (index, one) in said.iter().enumerate() {
        let mut before = said.iter().take(index);
        if before.any(|other| other.content == one.content && other.number == one.number)
            && let Some(slot) = found.get_mut(index)
        {
            *slot = Some(Found::Twice);
        }
    }
    let by_number = |one: &Allergy, held: &Allergy| {
        is_mine(one, held) && one.number.is_some() && one.number == held.number
    };
    let by_content = |one: &Allergy, held: &Allergy| {
        is_of_it(one, held) && one.content == held.content && !is_apart(one, held)
    };
    let rules: [Rule<'_>; 2] = [&by_number, &by_content];
    for rule in rules {
        for (one, slot) in said.iter().zip(&mut found) {
            if slot.is_some() {
                continue;
            }
            let place = held
                .iter()
                .enumerate()
                .find(|(place, held)| !met.contains(place) && rule(one, held));
            if let Some((place, stands)) = place {
                met.insert(place);
                *slot = Some(if stands.content == one.content {
                    Found::Held(place)
                } else {
                    Found::Other(place)
                });
            }
        }
    }
    let open: Vec<usize> = (found.iter().enumerate())
        .filter(|(_, slot)| slot.is_none())
        .map(|(index, _)| index)
        .collect();
    let mut last = Vec::new();
    for index in &open {
        let Some(one) = said.get(*index) else {
            continue;
        };
        let left: Vec<usize> = (held.iter().enumerate())
            .filter(|(place, held)| {
                !met.contains(place) && is_of_it(one, held) && !is_apart(one, held)
            })
            .map(|(place, _)| place)
            .collect();
        let others = (open.iter().filter(|other| *other != index))
            .filter_map(|other| said.get(*other))
            .any(|other| other.allergen == one.allergen);
        last.push((
            *index,
            match left.as_slice() {
                [] => Found::New,
                [place] if !others => Found::Other(*place),
                _ => Found::Several,
            },
        ));
    }
    for (index, one) in last {
        if let Some(slot) = found.get_mut(index) {
            *slot = Some(one);
        }
    }
    found
        .into_iter()
        .map(|slot| slot.unwrap_or(Found::New))
        .collect()
}

/// Returns the allergy among `held` that its sender deleted and `one` names.
pub(super) fn deleted<'h>(held: &'h [Allergy], one: &Allergy) -> Option<&'h Allergy> {
    held.iter().rev().find(|gone| {
        gone.resource.is_none()
            && gone.sender == one.sender
            && if one.number.is_some() && gone.number.is_some() {
                one.number == gone.number
            } else {
                one.allergen.is_some() && one.allergen == gone.allergen
            }
    })
}

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::parse::lex::lex;

    use super::{Act, Allergy, Found, Place, Word, deleted, find, said};
    use crate::identity::store::MemoryStore;

    /// What the one `segment` of a message says.
    fn read(segment: &str) -> (Result<Act, Word>, Allergy) {
        let text =
            format!("MSH|^~\\&|ADT|NORTHLAB|||20261204100000||ADT^A08|1|P|2.5.1\r{segment}\r");
        let message = lex(&text, Charset::Ascii)
            .expect("the message lexes")
            .message;
        let place = Place {
            segment: if segment.starts_with("AL1") {
                "AL1"
            } else {
                "IAM"
            },
            sequence: 1,
            position: 0,
            url: String::new(),
            text: String::new(),
        };
        let store = MemoryStore::default();
        let found = said(&message, &place, ("ADT", "NORTHLAB"), &store).expect("an allergy");
        (found.act, found.allergy)
    }

    /// The allergy `segment` states, as the record holds it.
    fn stands(segment: &str) -> Allergy {
        Allergy {
            resource: Some(String::from("a-1")),
            ..read(segment).1
        }
    }

    /// Which of `held` each of `segments` is.
    fn found(held: &[Allergy], segments: &[&str]) -> Vec<Found> {
        let said: Vec<Allergy> = segments.iter().map(|one| read(one).1).collect();
        find(held, &said.iter().collect::<Vec<_>>())
    }

    const PENICILLIN: &str = "AL1|1|DA|7980^Penicillin^RXNORM|SV|Rash";

    #[test]
    fn an_allergy_is_told_by_its_allergen_and_its_content() {
        let held = [stands(PENICILLIN)];
        let changed = PENICILLIN.replace("SV", "MO");
        let other = "AL1|2|FA|91935009^Peanut^SCT|MO|Hives";
        let again = PENICILLIN.replace("AL1|1", "AL1|2");
        assert_eq!(
            vec![Found::New, Found::Held(0)],
            found(&held, &[other, &again]),
            "its place in the list says nothing"
        );
        assert_eq!(vec![Found::Other(0)], found(&held, &[&changed]));
        assert_eq!(
            vec![Found::Held(0), Found::New],
            found(&held, &[PENICILLIN, &changed]),
            "the message says both"
        );
        assert_eq!(
            vec![Found::New, Found::Twice],
            found(&[], &[PENICILLIN, &again])
        );
    }

    #[test]
    fn which_of_two_reactions_changed_is_never_guessed() {
        let itch = PENICILLIN.replace("Rash", "Itch");
        let shock = PENICILLIN.replace("Rash", "Anaphylaxis");
        let held = [stands(PENICILLIN), stands(&itch)];
        assert_eq!(vec![Found::Several], found(&held, &[&shock]));
        assert_eq!(
            vec![Found::Held(1), Found::Other(0)],
            found(&held, &[&itch, &shock])
        );
    }

    #[test]
    fn a_number_names_one_allergy_and_another_sender_none() {
        let iam = "IAM|1|DA|7980^Penicillin^RXNORM|SV|Rash|U|77^NORTH";
        let held = [stands(iam)];
        let renamed = iam.replace("7980^Penicillin", "723^Amoxicillin");
        assert_eq!(vec![Found::Other(0)], found(&held, &[&renamed]));
        assert_eq!(
            vec![Found::New],
            found(&held, &[&iam.replace("77^", "78^")])
        );
        assert_eq!(
            vec![Found::Held(0)],
            found(
                &[stands(PENICILLIN)],
                &["IAM|1|DA|7980^Penicillin^RXNORM|SV|Rash|X"]
            ),
            "without a number the allergen is its surrogate"
        );
        let mut foreign = stands(PENICILLIN);
        foreign.sender = foreign.content.clone();
        assert_eq!(vec![Found::New], found(&[foreign], &[PENICILLIN]));
    }

    #[test]
    fn a_deleted_allergy_is_found_as_one_that_is_gone() {
        let gone = Allergy {
            resource: None,
            ..stands(PENICILLIN)
        };
        let held = [gone];
        assert_eq!(vec![Found::New], found(&held, &[PENICILLIN]));
        assert!(deleted(&held, &read(PENICILLIN).1).is_some());
        assert!(deleted(&held, &read("AL1|1|FA|91935009^Peanut^SCT").1).is_none());
    }

    #[test]
    fn what_a_segment_does_is_read_from_its_action_code() {
        let iam = |code: &str| {
            read(&format!(
                "IAM|1|DA|7980^Penicillin^RXNORM|SV|Rash|{code}|77"
            ))
            .0
        };
        for (code, act) in [
            ("A^Add", Ok(Act::State)),
            ("U", Ok(Act::Update)),
            ("D", Ok(Act::Delete)),
            ("X", Ok(Act::Same)),
            ("", Err(Word::NoAction)),
            ("Z", Err(Word::NoAction)),
        ] {
            assert_eq!(act, iam(code), "{code}");
        }
        assert_eq!(Ok(Act::State), read(PENICILLIN).0);
        assert_eq!(Ok(Act::Delete), read("IAM|1|||||D|77").0);
        assert_eq!(
            Err(Word::Erroneous),
            read("IAM|1|DA|7980^Penicillin^RXNORM|||A|77||||||||||E").0
        );
        assert_eq!(
            Err(Word::EveryOne),
            read("AL1|\"\"|\"\"|\"\"|\"\"|\"\"|\"\"").0
        );
    }

    #[test]
    fn words_alone_are_no_allergy_and_with_a_reaction_they_are() {
        for alone in [
            "AL1|1||^NKDA",
            "AL1|1||NKA^No known allergies^L",
            "AL1|1||NKA^No known allergies^99ADT|U",
            "AL1|1||NKA^No known allergies",
        ] {
            assert_eq!(Err(Word::Undecided), read(alone).0, "{alone}");
        }
        for allergy in [
            "AL1|1||^Penicillin|SV",
            "AL1|1||PEN^Penicillin^L||Rash",
            "AL1|1||PEN^Penicillin^L^7980^Penicillin^RXNORM",
        ] {
            assert_eq!(Ok(Act::State), read(allergy).0, "{allergy}");
        }
        assert_eq!(Err(Word::Nameless), read("AL1|1|DA||SV|Rash").0);
    }
}
