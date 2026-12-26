// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a message says of its vaccinations, and whether each is one the record
//! holds.
//!
//! A registry sends the whole list of a patient again with every new
//! vaccination, each as an addition (RXA-21 `A`, HL7 v2.5.1 §4.14.7.21), so an
//! addition of one that is known adds nothing. No specification governs how a
//! receiver tells one vaccination from another: our own design.

use std::collections::BTreeMap;

use ferrobridge_hl7v2::parse::{Message, Segment};
use fhir_types::codec::Value;

use crate::hl7v2::said::{component, digest, named, number};
use crate::identity::placed::{Digest, Key};
use crate::identity::store::Store;
use crate::identity::vaccination::{Dose, Vaccinations};

/// What the digest of a vaccine is taken for.
const VACCINE: &str = "placed.vaccination.vaccine";

/// What the digest of a day is taken for.
const DAY: &str = "placed.vaccination.day";

/// What the digest of a time is taken for.
const TIME: &str = "placed.vaccination.time";

/// What the digest of a lot number is taken for.
const LOT: &str = "placed.vaccination.lot";

/// What the digest of all a message says of a vaccination is taken for.
const CONTENT: &str = "placed.vaccination.content";

/// The characters of a v2 time stamp that name the day.
const OF_THE_DAY: usize = 8;

/// The RXA fields that say something of the message and nothing of the
/// vaccination: the two counters (RXA-1, RXA-2), the action (RXA-21) and when
/// the sender's system took it in (RXA-22).
const OF_THE_MESSAGE: [usize; 4] = [1, 2, 21, 22];

/// One vaccination of a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    /// The place of its RXA among those of the message, from one.
    pub sequence: usize,
    /// The place of its ORC among those of the message, `None` without one.
    pub order: Option<usize>,
    /// What tells it from another.
    pub dose: Dose,
}

impl Said {
    /// Returns this vaccination with what `resource`, the `Immunization` the
    /// maps made of it, says of whether it was given and who saw it.
    #[must_use]
    pub fn told_by(mut self, resource: &Value) -> Self {
        let status = resource.get("status").and_then(Value::as_str);
        self.dose.given = status != Some("not-done");
        self.dose.told = matches!(resource.get("primarySource"), Some(Value::Bool(false)));
        self
    }
}

/// What the record says of a vaccination a message brings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Known {
    /// It holds another one, or none.
    New,
    /// It holds one that may be this one, and nothing says whether it is.
    Unsure,
    /// It holds one of the same vaccine and day, and one of the two is told from
    /// history.
    Told,
    /// It holds this one.
    Held,
}

/// What tells that a vaccination is one the record holds with other content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sign {
    /// Its order number.
    Number,
    /// Its vaccine, lot and time.
    Dose,
}

/// A vaccination the record holds with other content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Changed {
    /// What tells it is the same one.
    pub why: Sign,
    /// The logical id of the `Immunization` that stands.
    pub immunization: String,
}

/// How two vaccinations of one vaccine compare without a number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Alike {
    /// They are one.
    Same,
    /// One of them leaves out what would tell.
    Unsure,
    /// They are two.
    Apart,
}

/// Returns each RXA of `message`, in message order, as one that was given: the
/// maps read whether it was, and [`Said::told_by`] takes it from them.
///
/// `sender` is the sending application and facility, as the message's route
/// names them, and `store` takes the digests.
#[must_use]
pub fn doses(message: &Message, sender: (&str, &str), store: &dyn Store) -> Vec<Said> {
    let mut found = Vec::new();
    let mut order: Option<(usize, &Segment)> = None;
    let mut orders = 0_usize;
    let segments = message.segments();
    for (index, segment) in segments.iter().enumerate() {
        match segment.id() {
            "ORC" => {
                orders = orders.saturating_add(1);
                order = Some((orders, segment));
            }
            "RXA" => {
                let beside = segments
                    .iter()
                    .skip(index.saturating_add(1))
                    .take_while(|next| !matches!(next.id(), "ORC" | "RXA"))
                    .filter(|next| matches!(next.id(), "RXR" | "OBX" | "NTE"));
                // An order is the one vaccination's that follows it.
                let order = order.take();
                let number = order.and_then(|(_, order)| number(order, 3, sender));
                found.push(Said {
                    sequence: found.len().saturating_add(1),
                    order: order.map(|(place, _)| place),
                    dose: Dose {
                        immunization: String::new(),
                        number: number.map(|(issuer, number)| {
                            Digest::of(Key::of::<Vaccinations>(store, issuer, number).digest())
                        }),
                        given: true,
                        told: false,
                        vaccine: digest(store, VACCINE, [vaccine(segment)]),
                        day: digest(store, DAY, [day(segment)]),
                        time: time(segment).map(|time| digest(store, TIME, [time])),
                        lot: segment.text(15).map(|lot| digest(store, LOT, [lot])),
                        content: digest(store, CONTENT, content(segment, beside)),
                    },
                });
            }
            _ => {}
        }
    }
    found
}

/// Returns the vaccine of `administration`: its code (RXA-5.1), or its name
/// without one.
fn vaccine(administration: &Segment) -> &str {
    component(administration, 5, 1)
        .or_else(|| component(administration, 5, 2))
        .unwrap_or_default()
}

/// Returns the day of `administration` (RXA-3).
fn day(administration: &Segment) -> &str {
    let written = administration.text(3).unwrap_or_default();
    written.get(..OF_THE_DAY).unwrap_or(written)
}

/// Returns the time of `administration` (RXA-3), `None` when it names no more
/// than the day.
fn time(administration: &Segment) -> Option<&str> {
    let written = administration.text(3)?;
    let clock = written.as_bytes().get(OF_THE_DAY)?;
    clock.is_ascii_digit().then_some(written)
}

/// Returns what `administration` and the segments `beside` it say of the
/// vaccination.
///
/// A sender may count the observations through the whole message, so OBX-1 and
/// NTE-1 are left out, and a sub-id (OBX-4) is told by its place among those of
/// this vaccination.
fn content<'m>(
    administration: &'m Segment,
    beside: impl Iterator<Item = &'m Segment>,
) -> Vec<String> {
    let mut said: Vec<String> = named(administration)
        .filter(|(position, _)| !OF_THE_MESSAGE.contains(position))
        .map(|(_, text)| text)
        .collect();
    let mut groups: BTreeMap<String, usize> = BTreeMap::new();
    for segment in beside {
        for (position, text) in named(segment) {
            match (segment.id(), position) {
                ("OBX" | "NTE", 1) => {}
                ("OBX", 4) => {
                    let next = groups.len();
                    let group = groups.entry(text).or_insert(next);
                    said.push(format!("OBX-4={group}"));
                }
                _ => said.push(text),
            }
        }
    }
    said
}

/// Whether the order number of `one` names several vaccinations in `message`,
/// the vaccinations of its message.
fn shares_its_number(one: &Said, message: &[Said]) -> bool {
    message
        .iter()
        .any(|other| other.dose.number == one.dose.number && other.dose.content != one.dose.content)
}

/// Whether `one` and `other` give two lots.
fn of_two_lots(one: &Dose, other: &Dose) -> bool {
    one.lot.is_some() && other.lot.is_some() && one.lot != other.lot
}

/// Whether `one` and `other` are of one vaccine and day.
fn of_one_day(one: &Dose, other: &Dose) -> bool {
    one.vaccine == other.vaccine && one.day == other.day
}

/// Returns how `one` and `other` compare by vaccine, lot and time. Two times of
/// one day tell no more than a time that is missing: a sender can write another
/// one, or the same one to the second.
fn alike(one: &Dose, other: &Dose) -> Alike {
    if !of_one_day(one, other) || of_two_lots(one, other) {
        Alike::Apart
    } else if one.lot.is_some() && one.lot == other.lot && one.time == other.time {
        Alike::Same
    } else {
        Alike::Unsure
    }
}

/// Returns what `held`, the vaccinations of the patient, says of `one` of the
/// vaccinations of `message`.
///
/// The order number (ORC-3) decides when both have one. Some senders give one
/// number to several vaccinations, and all that were not given `9999`, as the
/// guide of the CDC has it, so such a number names no single one. Without a
/// number on both the vaccine, the lot and the time decide.
///
/// Two kinds are never one: a vaccination that is given is not the one that was
/// refused before, and one told from history is not the one that was seen given.
///
/// # Errors
///
/// Returns [`Changed`] for one the record holds with other content.
pub fn judge(held: &[Dose], one: &Said, message: &[Said]) -> Result<Known, Changed> {
    let said = &one.dose;
    let numbered = |dose: &&Dose| said.number.is_some() && dose.number == said.number;
    let unnumbered = |dose: &&Dose| said.number.is_none() || dose.number.is_none();
    let is_it = |dose: &Dose| dose.content == said.content;
    if held
        .iter()
        .any(|dose| (numbered(&dose) || unnumbered(&dose)) && is_it(dose))
    {
        return Ok(Known::Held);
    }
    let changed = |why, dose: &Dose| Changed {
        why,
        immunization: dose.immunization.clone(),
    };
    let new = if held
        .iter()
        .any(|dose| dose.told != said.told && of_one_day(dose, said))
    {
        Known::Told
    } else {
        Known::New
    };
    let comparable: Vec<&Dose> = held
        .iter()
        .filter(|dose| dose.told == said.told && (dose.given || !said.given))
        .collect();
    let of_number: Vec<&Dose> = comparable.iter().copied().filter(numbered).collect();
    if !of_number.is_empty() {
        // One the message says again as it stands is no other lot of this one.
        let stands = |dose: &Dose| {
            message
                .iter()
                .any(|other| other.dose.number == dose.number && other.dose.content == dose.content)
        };
        let same = of_number
            .iter()
            .find(|dose| of_one_day(dose, said) && (!of_two_lots(dose, said) || !stands(dose)));
        if let Some(dose) = same {
            return Err(changed(Sign::Number, dose));
        }
        let given: Vec<&&Dose> = of_number.iter().filter(|dose| dose.given).collect();
        return match given.as_slice() {
            [dose] if said.given && !shares_its_number(one, message) => {
                Err(changed(Sign::Number, dose))
            }
            _ => Ok(new),
        };
    }
    let others: Vec<&Dose> = comparable.into_iter().filter(unnumbered).collect();
    if let Some(dose) = others.iter().find(|dose| alike(dose, said) == Alike::Same) {
        return Err(changed(Sign::Dose, dose));
    }
    Ok(
        if others.iter().any(|dose| alike(dose, said) == Alike::Unsure) {
            Known::Unsure
        } else {
            new
        },
    )
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::parse::lex::lex;
    use fhir_types::codec::Value;

    use super::{Known, Said, Sign, doses, judge, shares_its_number};
    use crate::identity::placed::Digest;
    use crate::identity::store::MemoryStore;
    use crate::identity::vaccination::Dose;

    /// What a message of `segments` says of its vaccinations.
    fn said(segments: &[&str]) -> Vec<Said> {
        let text = format!(
            "MSH|^~\\&|VAX|NORTHLAB|||20261204100000||VXU^V04|1|P|2.5.1\r{}\r",
            segments.join("\r")
        );
        let message = lex(&text, Charset::Ascii)
            .expect("the message lexes")
            .message;
        doses(&message, ("VAX", "NORTHLAB"), &MemoryStore::default())
    }

    /// The one vaccination of vaccine `vaccine` at `time` from `lot`, numbered
    /// `number` when it is not empty.
    fn one(number: &str, vaccine: &str, time: &str, lot: &str) -> Said {
        let rxa = format!("RXA|0|1|{time}||{vaccine}^^CVX|0.5|||||||||{lot}|||||CP|A");
        let order = format!("ORC|RE||{number}");
        said(&[&order, &rxa]).remove(0)
    }

    /// What the record holds after the vaccinations `said`.
    fn held(said: &[&Said]) -> Vec<Dose> {
        said.iter().map(|one| one.dose.clone()).collect()
    }

    /// What the vaccinations `held` say of `one` in `message`, and by what sign.
    fn judged(held: &[Dose], one: &Said, message: &[&Said]) -> Result<Known, Sign> {
        let message: Vec<Said> = message.iter().map(|one| (*one).clone()).collect();
        judge(held, one, &message).map_err(|changed| changed.why)
    }

    /// `one` with a resource that says `member` is `value`.
    fn with(one: Said, member: &str, value: Value) -> Said {
        one.told_by(&Value::Object(BTreeMap::from([(member.to_owned(), value)])))
    }

    /// `one` as it is told from history.
    fn from_history(one: Said) -> Said {
        let mut told = with(one, "primarySource", Value::Bool(false));
        told.dose.content = Digest::of(b"told from history");
        told
    }

    /// The time of every case that names one.
    const AT: &str = "20261204080000+0100";

    #[test]
    fn the_same_vaccination_is_held_with_and_without_a_number() {
        for number in ["V-1", ""] {
            for lot in ["LOT-1", ""] {
                let same = one(number, "141", AT, lot);
                assert_eq!(
                    Ok(Known::Held),
                    judged(&held(&[&same]), &same, &[&same]),
                    "{number}/{lot}"
                );
            }
        }
    }

    #[test]
    fn the_same_number_with_other_content_is_refused() {
        let held = held(&[&one("V-1", "141", AT, "LOT-1")]);
        for other in [
            one("V-1", "141", AT, "LOT-2"),
            one("V-1", "141", AT, ""),
            one("V-1", "133", AT, "LOT-1"),
            one("V-1", "141", "20261205080000+0100", "LOT-1"),
        ] {
            assert_eq!(Err(Sign::Number), judged(&held, &other, &[&other]));
        }
    }

    #[test]
    fn a_number_of_several_vaccinations_names_no_single_one() {
        let first = one("V-1", "141", AT, "LOT-1");
        let held = held(&[&first]);
        let other = one("V-1", "133", AT, "LOT-9");
        assert_eq!(Ok(Known::New), judged(&held, &other, &[&first, &other]));
        let changed = one("V-1", "141", AT, "");
        assert_eq!(
            Err(Sign::Number),
            judged(&held, &changed, &[&changed, &other])
        );
    }

    #[test]
    fn a_corrected_lot_under_a_shared_number_is_no_new_vaccination() {
        let (first, second) = (
            one("V-1", "141", AT, "LOT-1"),
            one("V-1", "133", AT, "LOT-2"),
        );
        let held = held(&[&first, &second]);
        let changed = one("V-1", "141", AT, "LOT-9");
        assert_eq!(
            Err(Sign::Number),
            judged(&held, &changed, &[&changed, &second])
        );
        assert_eq!(
            Ok(Known::New),
            judged(&held, &changed, &[&first, &second, &changed]),
            "the first one stands beside it in the message"
        );
    }

    /// One of `vaccine` that was not given, under the number `number`.
    fn refused(number: &str, vaccine: &str) -> Said {
        let order = format!("ORC|RE||{number}");
        let rxa = format!("RXA|0|1|{AT}||{vaccine}^^CVX|999||||||||||||00^No^NIP002||RE|A");
        let one = said(&[&order, &rxa]).remove(0);
        with(one, "status", Value::String(String::from("not-done")))
    }

    #[test]
    fn two_vaccinations_that_were_not_given_share_a_number() {
        let held = held(&[&refused("9999", "141")]);
        assert!(!held[0].given);
        for (vaccine, expected) in [("141", Known::Held), ("133", Known::New)] {
            let next = refused("9999", vaccine);
            assert_eq!(Ok(expected), judged(&held, &next, &[&next]));
        }
    }

    #[test]
    fn one_that_is_given_after_a_refusal_is_never_lost() {
        let given = one("V-1", "141", "20261204150000+0100", "LOT-1");
        let refusal = refused("V-1", "141");
        assert_eq!(
            Ok(Known::New),
            judged(&held(&[&refusal]), &given, &[&given])
        );
        assert_eq!(
            Err(Sign::Number),
            judged(&held(&[&given]), &refusal, &[&refusal]),
            "that a given one was not given is a correction"
        );
    }

    #[test]
    fn one_told_from_history_stands_beside_the_one_seen_given() {
        for (told, seen) in [("V-1", "V-1"), ("P-1", "V-1"), ("", "V-1"), ("", "")] {
            let told = from_history(one(told, "141", "20261204", ""));
            let seen = one(seen, "141", AT, "LOT-1");
            assert_eq!(Ok(Known::Told), judged(&held(&[&told]), &seen, &[&seen]));
            assert_eq!(Ok(Known::Told), judged(&held(&[&seen]), &told, &[&told]));
            let later = one("V-1", "141", "20261205", "");
            assert_eq!(Ok(Known::New), judged(&held(&[&told]), &later, &[&later]));
        }
    }

    #[test]
    fn without_a_number_the_vaccine_the_lot_and_the_time_tell() {
        let held = held(&[&one("", "141", AT, "LOT-1")]);
        for (other, expected) in [
            (one("", "141", AT, "LOT-2"), Known::New),
            (one("", "133", AT, "LOT-1"), Known::New),
            (one("", "141", "20261205080000+0100", "LOT-1"), Known::New),
            (
                one("", "141", "20261204080500+0100", "LOT-1"),
                Known::Unsure,
            ),
            (one("", "141", "202612040800+0100", "LOT-1"), Known::Unsure),
            (one("", "141", AT, ""), Known::Unsure),
            (one("", "141", "20261204", "LOT-1"), Known::Unsure),
        ] {
            assert_eq!(Ok(expected), judged(&held, &other, &[&other]), "{other:?}");
        }
        let mut changed = one("", "141", AT, "LOT-1");
        changed.dose.content = Digest::of(b"other content");
        assert_eq!(Err(Sign::Dose), judged(&held, &changed, &[&changed]));
    }

    #[test]
    fn one_without_a_number_is_held_against_one_that_has_one() {
        let held = held(&[&one("V-1", "141", AT, "LOT-1")]);
        let unnumbered = one("", "141", AT, "LOT-1");
        assert_eq!(Ok(Known::Held), judged(&held, &unnumbered, &[&unnumbered]));
        let numbered = one("V-2", "141", AT, "LOT-1");
        assert_eq!(
            Ok(Known::New),
            judged(&held, &numbered, &[&numbered]),
            "two numbers are two vaccinations"
        );
    }

    #[test]
    fn a_place_in_the_message_says_nothing_of_a_vaccination() {
        let rxa = "RXA|0|1|20261204||141^^CVX|0.5|||||||||LOT-1|||||CP|A";
        let first = said(&["ORC|RE||V-1", rxa, "OBX|1|TX|A^^L|1|text"]);
        let later = said(&[
            "ORC|RE||V-0",
            "RXA|0|1|20261201||133^^CVX|0.5|||||||||LOT-0|||||CP|A",
            "OBX|1|TX|A^^L|1|other",
            "ORC|RE||V-1",
            "RXA|0|2|20261204||141^^CVX|0.5|||||||||LOT-1|||||CP||20261205",
            "OBX|2|TX|A^^L|2|text",
        ]);
        assert_eq!(first[0].dose, later[1].dose);
        assert_eq!((2, Some(2)), (later[1].sequence, later[1].order));
        let changed = said(&["ORC|RE||V-1", rxa, "OBX|1|TX|A^^L|1|changed"]);
        assert_ne!(first[0].dose.content, changed[0].dose.content);
    }

    #[test]
    fn an_order_numbers_the_one_vaccination_after_it() {
        let found = said(&[
            "ORC|RE||V-1",
            "RXA|0|1|20261204||141^^CVX|0.5",
            "RXA|0|1|20261204||133^^CVX|0.5",
            "ORC|RE||V-1",
            "RXA|0|1|20261204||20^^CVX|0.5",
        ]);
        assert!(found[0].dose.number.is_some());
        assert_eq!(None, found[1].dose.number);
        assert!(shares_its_number(&found[0], &found));
        assert!(!shares_its_number(&found[0], &found[..1]));
    }
}
