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

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use ferrobridge_hl7v2::map::carried::Carried;
use ferrobridge_hl7v2::parse::{Field, Message, Segment};
use fhir_types::codec::Value;
use fhirconnect::engine::origin::OriginalContent;

use super::allergy_terms::{is_known, quoted};
use super::allergy_words::Word;
use crate::hl7v2::answer::Settled;
use crate::hl7v2::beside::{FORMALISM, written};
use crate::hl7v2::correction::bundle::of_kind;
use crate::hl7v2::said::{component, digest, named, number, valued};
use crate::identity::allergy::{Allergies, Allergy};
use crate::identity::placed::{Digest, Key};
use crate::identity::store::Store;
use crate::terminology::Translator;

/// The R4 type an allergy is mapped as.
pub(in crate::hl7v2) const ALLERGY: &str = "AllergyIntolerance";

/// What the digest of a sender is taken for.
const SENDER: &str = "placed.allergy.sender";

/// What the digest of an allergen is taken for.
const ALLERGEN: &str = "placed.allergy.allergen";

/// What the digest of all a message says of an allergy is taken for.
const CONTENT: &str = "placed.allergy.content";

/// What the digest of a field an AL1 and an IAM both have is taken for.
const SHARED: &str = "placed.allergy.shared";

/// The position of the type in an AL1 and an IAM.
const TYPE: usize = 2;

/// The position of the severity in an AL1 and an IAM.
pub(super) const SEVERITY: usize = 4;

/// The position of the reactions in an AL1 and an IAM.
const REACTION: usize = 5;

/// The position of the action code in an IAM.
const ACTION: usize = 6;

/// The position of the reason of the action in an IAM.
const REASON: usize = 8;

/// The position of the clinical status in an IAM.
pub(super) const STATUS: usize = 17;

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
    /// Whether the terminology server knows its allergen. Where it does not, or did not say,
    /// nothing tells whether the allergen is one, whatever stands beside it.
    pub(super) is_known: bool,
}

/// Returns the allergies of `message` that a mapping takes, by the elements its
/// fields were `carried` to, and writes in the note of each what the published
/// maps have no element for: the severity and the clinical status, as sent.
///
/// An entry that claims no profile goes to no mapping and is left out.
///
/// # Errors
///
/// Returns how the message settles when the terminology server does not answer.
// NOTE: HL7 v2-to-FHIR, segment-al1-to-allergyintolerance: AL1-4 is a criticality or the severity
// of the reaction, which no field says, and no published map takes table 0438 (IAM-17).
pub(in crate::hl7v2) async fn brought(
    message: &Message,
    carried: &[Carried],
    bundle: &mut Value,
    translator: &Translator,
) -> Result<Vec<Place>, Settled> {
    let entries: BTreeMap<String, usize> = of_kind(bundle, ALLERGY)
        .into_iter()
        .filter(|(_, _, resource)| resource.get("meta").is_some())
        .map(|(position, url, _)| (url.to_owned(), position))
        .collect();
    if entries.is_empty() {
        return Ok(Vec::new());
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
        let is_known = match substance(bundle, *position) {
            Some(code) => match is_known(translator, code).await {
                // What says that there is an allergy waits for no server to say so.
                Err(_) if is_stated(sent) => false,
                known => known?,
            },
            None => false,
        };
        let quoted = quoted((segment, sent), translator).await;
        write_note(bundle, *position, (segment, quoted));
        found.push(Place {
            segment,
            sequence,
            position: *position,
            url: url.clone(),
            text: written(sent, separator),
            is_known,
        });
    }
    Ok(found)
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

/// Returns the allergen of the resource at `position`.
fn substance(bundle: &Value, position: usize) -> Option<&Value> {
    let entry = bundle.get("entry")?.as_array()?.get(position)?;
    entry.get("resource")?.get("code")
}

/// Writes `quoted` in the note of the resource at `position`, which the segment
/// `id` states, and takes away the status the maps write from a code that is none
/// of FHIR's.
fn write_note(bundle: &mut Value, position: usize, (id, quoted): (&str, String)) {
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
    if id == "IAM" {
        resource.remove("clinicalStatus");
    }
    if quoted.is_empty() {
        return;
    }
    let note = Value::Object(BTreeMap::from([(
        String::from("text"),
        Value::String(quoted),
    )]));
    let notes = resource
        .entry(String::from("note"))
        .or_insert_with(|| Value::Array(Vec::new()));
    if let Value::Array(notes) = notes {
        notes.push(note);
    }
}

/// What a message does with an allergy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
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
    /// Its set id, when it has one.
    pub(super) set_id: Option<u16>,
    /// What it does, or why nothing can be done.
    pub(super) act: Result<Act, Word>,
    /// What tells it from another, with nothing of where it is stored.
    pub(super) allergy: Allergy,
    /// The fields it states.
    pub(super) fields: Vec<usize>,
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
        shared: shared(segment, is_change, store),
        at: None,
        listed: !is_change,
        by_change: is_change,
        is_known: place.is_known,
        answered: None,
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
            } else if is_change && is_erroneous(segment) {
                Err(Word::Erroneous)
            } else if is_called_erroneous(message, (place, segment)) {
                Err(Word::CalledErroneous)
            } else if place.is_known || is_stated(segment) {
                Ok(act)
            } else {
                Err(Word::Undecided)
            }
        })
    };
    let fields = named(segment).map(|(position, _)| position);
    let fields = fields.filter(|position| *position != 1).collect();
    // A set id is a number of up to four digits (HL7 v2.5.1, data type SI).
    let set_id = segment.field(1).map(Field::written);
    let set_id = set_id.and_then(|written| written.parse().ok());
    Some(Said {
        set_id,
        act,
        allergy,
        fields,
    })
}

/// Whether `segment`, an IAM, calls its allergy erroneous.
// NOTE: HL7 v2.5.1 table 0438: `E` is erroneous.
fn is_erroneous(segment: &Segment) -> bool {
    component(segment, STATUS, 1) == Some("E")
}

/// Whether another IAM of `message` calls the allergy of `segment`, the one at `place`,
/// erroneous: it names the same allergen, and no two numbers tell the two apart.
///
/// That IAM counts wherever it stands, also in a message whose structure has none.
fn is_called_erroneous(message: &Message, (place, segment): (&Place, &Segment)) -> bool {
    let (allergen, number) = (valued(segment, 3), valued(segment, 7));
    let number = number.filter(|_| place.segment == "IAM");
    stated(message)
        .filter(|(id, sequence, _)| {
            *id == "IAM" && (*id, *sequence) != (place.segment, place.sequence)
        })
        .any(|(_, _, other)| {
            let is_apart = (number.zip(valued(other, 7))).is_some_and(|(own, other)| own != other);
            is_erroneous(other) && allergen.is_some() && allergen == valued(other, 3) && !is_apart
        })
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

/// Returns the digest of each field `segment` shares with the other segment of an
/// allergy: the type, the severity, the reaction and the date. A code counts by
/// itself, since its text and its system may come or not.
fn shared(segment: &Segment, is_change: bool, store: &dyn Store) -> [Option<Digest>; 4] {
    let onset = if is_change { 11 } else { 6 };
    [TYPE, SEVERITY, REACTION, onset].map(|field| {
        let written = segment.field(field).filter(|field| field.is_valued())?;
        let code = component(segment, field, 1).filter(|_| [TYPE, SEVERITY].contains(&field));
        let said = code.map_or_else(|| Cow::from(written.written()), Cow::from);
        Some(digest(store, SHARED, [said]))
    })
}

/// Whether `segment` has a severity or a reaction, which only an allergy has.
///
/// A code the terminology server knows is judged by the mapping, which refuses each
/// that says "none known". Words and any other code can say the same, and nothing
/// tells.
// NOTE: HL7 v2.5.1 table 0128: `U` is an unknown severity.
fn is_stated(segment: &Segment) -> bool {
    let is_valued = segment.field(REACTION).is_some_and(Field::is_valued);
    (is_valued && component(segment, REACTION, 1) != Some("\"\""))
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
    /// The one another segment of the message means, which says all that this says.
    Twice,
    /// One the message both deletes and states.
    Contradicted,
}

/// Whether `one` and `other`, of one message, are about one allergy: the same
/// number, or the same allergen with nothing in one that the other does not say.
fn is_one(one: &Allergy, other: &Allergy) -> bool {
    if one.number.is_some() && other.number.is_some() {
        return one.number == other.number;
    }
    one.allergen.is_some()
        && one.allergen == other.allergen
        && (one.adds_nothing_to(other) || other.adds_nothing_to(one))
}

/// Returns what the other segments of the message make of the one at `index`.
///
/// Of several that say the same one counts: an IAM before an AL1, which has fewer
/// fields, and one that adds the allergy before one that says it is unchanged.
fn beside_others(said: &[&Said], index: usize) -> Option<Found> {
    let one = said.get(index)?;
    let act = one.act.ok()?;
    let rank = |said: &Said, act: Act, index: usize| (said.allergy.listed, act, index);
    let mut found = None;
    for (at, other) in said.iter().enumerate().filter(|(at, _)| *at != index) {
        let Ok(does) = other.act else { continue };
        if !is_one(&one.allergy, &other.allergy) {
            continue;
        }
        if (act == Act::Delete) != (does == Act::Delete) {
            return Some(Found::Contradicted);
        }
        let is_said = one.allergy.content == other.allergy.content
            || (one.allergy.listed && other.allergy.by_change)
                && one.allergy.adds_nothing_to(&other.allergy);
        if is_said && rank(other, does, at) < rank(one, act, index) {
            found = Some(Found::Twice);
        }
    }
    found
}

/// Whether an allergy of the message is one of the record.
type Rule<'r> = &'r dyn Fn(&Allergy, &Allergy) -> bool;

/// Returns for each of `said`, the allergies of one message, which of `held` it
/// is. Only one that stands and that the same sender stated is.
///
/// | It is the one of the record that | when |
/// |---|---|
/// | has its number | unless that was of words a person said to be none, and it names another allergen |
/// | has its allergen and says the same | no two numbers tell them apart |
/// | has its allergen, was stated by an IAM and an AL1 adds nothing to it | no two numbers tell them apart |
/// | has its allergen | the record and the message have no second one left |
pub(super) fn find(held: &[Allergy], said: &[&Said]) -> Vec<Found> {
    let mut found: Vec<Option<Found>> = (0..said.len())
        .map(|index| beside_others(said, index))
        .collect();
    let said: Vec<&Allergy> = said.iter().map(|one| &one.allergy).collect();
    let mut met: BTreeSet<usize> = BTreeSet::new();
    let is_mine =
        |one: &Allergy, held: &Allergy| held.resource.is_some() && held.sender == one.sender;
    let is_apart = |one: &Allergy, held: &Allergy| one.number.is_some() && held.number.is_some();
    let is_of_it = |one: &Allergy, held: &Allergy| {
        is_mine(one, held) && one.allergen.is_some() && one.allergen == held.allergen
    };
    let by_number = |one: &Allergy, held: &Allergy| {
        is_mine(one, held) && one.number.is_some() && one.number == held.number && !one.reuses(held)
    };
    let by_content = |one: &Allergy, held: &Allergy| {
        is_of_it(one, held) && says_the_same(one, held) && !is_apart(one, held)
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
                *slot = Some(if says_the_same(one, stands) {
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

/// Whether `one`, which the message says, leaves nothing to write in `held`.
///
/// An AL1 has no field for a status, a number or a reporter, so it says nothing of
/// those a message of changes stated.
fn says_the_same(one: &Allergy, held: &Allergy) -> bool {
    if held.by_change && !one.by_change {
        one.adds_nothing_to(held)
    } else {
        one.content == held.content
    }
}

/// Returns the place among `held` of the allergy its sender deleted and `one` names.
pub(super) fn deleted(held: &[Allergy], one: &Allergy) -> Option<usize> {
    held.iter().rposition(|gone| {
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
    use ferrobridge_operator_api::failures::Says;

    use super::{Act, Allergy, Found, Place, Said, Word, deleted, find, said};
    use crate::identity::store::MemoryStore;

    /// What the one `segment` of a message says, whose allergen the terminology
    /// server does not know.
    fn read(segment: &str) -> (Result<Act, Word>, Allergy) {
        let said = read_as(segment, false);
        (said.act, said.allergy)
    }

    /// What the one `segment` of a message says.
    fn read_as(segment: &str, is_known: bool) -> Said {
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
            is_known,
        };
        let store = MemoryStore::default();
        said(&message, &place, ("ADT", "NORTHLAB"), &store).expect("an allergy")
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
        let said: Vec<Said> = segments.iter().map(|one| read_as(one, true)).collect();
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

    /// Words that a person said to be none no longer hold their number against an allergen.
    #[test]
    fn the_number_of_words_that_were_none_names_the_next_allergen() {
        let real = "IAM|1|DA|7980^Penicillin^RXNORM|SV|Rash|U|77^NORTH";
        let words = real.replace("7980^Penicillin^RXNORM", "NKDA^^L");
        let open = stands(&words);
        let none = Allergy {
            answered: Some(Says::SaysThereIsNone),
            ..open.clone()
        };
        assert_eq!(vec![Found::Other(0)], found(&[open], &[real]));
        let held = [none, stands(PENICILLIN)];
        assert_eq!(vec![Found::New], found(&held[..1], &[real]));
        assert_eq!(vec![Found::Other(1)], found(&held, &[real]));
        assert_eq!(vec![Found::Held(0)], found(&held, &[&words]));
    }

    #[test]
    fn a_list_says_nothing_of_what_only_an_iam_has_a_field_for() {
        let suspect = "IAM|1|DA|7980^Penicillin^RXNORM|SV^Severe^HL70128|Rash|A|77||||2019||||||S";
        let held = [stands(suspect)];
        for same in [PENICILLIN, "AL1|1|DA|7980^Penicillin^RXNORM|||2019"] {
            assert_eq!(vec![Found::Held(0)], found(&held, &[same]), "{same}");
        }
        for other in [
            PENICILLIN.replace("Rash", "Itch"),
            PENICILLIN.replace("SV", "MO"),
            format!("{PENICILLIN}|2020"),
        ] {
            assert_eq!(vec![Found::Other(0)], found(&held, &[&other]), "{other}");
        }
        assert_eq!(
            vec![Found::Other(0)],
            found(&[stands(PENICILLIN)], &[suspect]),
            "an IAM says more than the list did"
        );
        assert_eq!(
            vec![Found::Twice, Found::New],
            found(&[], &[PENICILLIN, suspect])
        );
    }

    #[test]
    fn a_message_that_deletes_and_states_one_allergy_contradicts_itself() {
        let add = "IAM|2|DA|7980^Penicillin^RXNORM|SV|Rash|A";
        let delete = add.replace("|A", "|D");
        let bare = "IAM|1|DA|7980^Penicillin^RXNORM|||D";
        for held in [Vec::new(), vec![stands(PENICILLIN)]] {
            for pair in [[delete.as_str(), add], [add, bare], [bare, PENICILLIN]] {
                assert_eq!(
                    vec![Found::Contradicted; 2],
                    found(&held, &pair),
                    "{pair:?}"
                );
            }
        }
        let itch = add.replace("Rash", "Itch");
        assert_eq!(
            vec![Found::Held(0), Found::New],
            found(&[stands(PENICILLIN)], &[&delete, &itch]),
            "another reaction is another one"
        );
        let same = add.replace("|A", "|X");
        assert_eq!(vec![Found::Twice, Found::New], found(&[], &[&same, add]));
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
        for allergy in ["AL1|1||^Penicillin|SV", "AL1|1||PEN^Penicillin^L||Rash"] {
            assert_eq!(Ok(Act::State), read(allergy).0, "{allergy}");
        }
        let known = "AL1|1||PEN^Penicillin^L^7980^Penicillin^RXNORM";
        assert_eq!(Ok(Act::State), read_as(known, true).act);
        assert_eq!(Err(Word::Nameless), read("AL1|1|DA||SV|Rash").0);
    }
}
