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

/// What the digest of a year, a month or a day is taken for.
const DAY: &str = "placed.vaccination.day";

/// What the digest of a time is taken for.
const TIME: &str = "placed.vaccination.time";

/// What the digest of a lot number is taken for.
const LOT: &str = "placed.vaccination.lot";

/// What the digest of all a message says of a vaccination is taken for.
const CONTENT: &str = "placed.vaccination.content";

/// The characters of a v2 time stamp that name the day.
const OF_THE_DAY: usize = 8;

/// The characters of a v2 time stamp that name the year, the month and the day.
const DATE: [usize; 3] = [4, 6, OF_THE_DAY];

/// The order number senders give what has none, as the guide of the CDC asks for
/// a vaccination that was not given.
const NO_NUMBER: &str = "9999";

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
    /// Whether its order number is its own, which `9999` is not.
    pub numbered: bool,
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
    Unsure(Doubt),
    /// It holds this one.
    Held,
}

/// Why a vaccination may be one the record holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Doubt {
    /// Both are of one vaccine and day.
    Day,
    /// Both are of one vaccine and day, and one of the two is told from history.
    Told,
    /// Both have one order number.
    Number,
    /// Both are of one vaccine, and one of the two names no day that tells them
    /// apart.
    Undated,
}

/// What tells that a vaccination is one the record holds with other content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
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
                let when = when(segment, store);
                let dated = when.len() == DATE.len();
                let number = order
                    .and_then(|(_, order)| number(order, 3, sender))
                    .filter(|(_, number)| dated || *number != NO_NUMBER);
                found.push(Said {
                    sequence: found.len().saturating_add(1),
                    order: order.map(|(place, _)| place),
                    numbered: number.is_some_and(|(_, number)| number != NO_NUMBER),
                    dose: Dose {
                        immunization: String::new(),
                        number: number.map(|(issuer, number)| {
                            Digest::of(Key::of::<Vaccinations>(store, issuer, number).digest())
                        }),
                        given: true,
                        told: false,
                        vaccine: digest(store, VACCINE, [vaccine(segment)]),
                        when,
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

/// Returns the digest of the year, the month and the day of `administration`
/// (RXA-3), as far as it names them.
fn when(administration: &Segment, store: &dyn Store) -> Vec<Digest> {
    let written = administration.text(3).unwrap_or_default();
    let digits = written.bytes().take_while(u8::is_ascii_digit).count();
    DATE.into_iter()
        .filter(|end| *end <= digits)
        .filter_map(|end| written.get(..end))
        .map(|part| digest(store, DAY, [part]))
        .collect()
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

/// Whether `one` and `other` have one order number.
fn of_one_number(one: &Dose, other: &Dose) -> bool {
    one.number.is_some() && one.number == other.number
}

/// Whether `one` and `other` have two order numbers.
fn of_two_numbers(one: &Dose, other: &Dose) -> bool {
    one.number.is_some() && other.number.is_some() && one.number != other.number
}

/// Whether `one` and `other` give two lots.
fn of_two_lots(one: &Dose, other: &Dose) -> bool {
    one.lot.is_some() && other.lot.is_some() && one.lot != other.lot
}

/// Whether `one` and `other` are of one vaccine, and no part of the date both
/// name differs.
pub(super) fn may_be_of_one_day(one: &Dose, other: &Dose) -> bool {
    let mut both = one.when.iter().zip(&other.when);
    one.vaccine == other.vaccine && both.all(|(one, other)| one == other)
}

/// Whether `one` and `other` are of one vaccine and day, which both name.
fn of_one_day(one: &Dose, other: &Dose) -> bool {
    one.is_dated() && other.is_dated() && may_be_of_one_day(one, other)
}

/// Whether `held` and `said` say the same under no two numbers, and without a
/// day under one number or under none.
pub(super) fn same(held: &Dose, said: &Dose) -> bool {
    let one_number = held.number == said.number
        || (said.is_dated() && (held.number.is_none() || said.number.is_none()));
    one_number && held.content == said.content
}

/// Whether nothing tells `dose` from another one that says the same: it names
/// neither a day nor a number, so only how many there are says something.
pub(super) const fn is_counted(dose: &Dose) -> bool {
    !dose.is_dated() && dose.number.is_none()
}

/// Whether `message` says `one` twice: before it under the same number, or anywhere
/// under a number when it has none itself.
pub(super) fn is_said_twice(one: &Said, message: &[Said]) -> bool {
    !is_counted(&one.dose)
        && message
            .iter()
            .filter(|other| other.dose.content == one.dose.content)
            .any(|other| {
                let before = other.sequence < one.sequence;
                (before && other.dose.number == one.dose.number)
                    || (one.dose.number.is_none() && other.dose.number.is_some())
            })
}

/// Gives the first of `held` that says the same as `one` without a number the number
/// of `one`, and returns it; `None` when one of them has that number, and when `one`
/// has none of its own.
pub(super) fn take_number<'h>(held: &'h mut [Dose], one: &Said) -> Option<&'h Dose> {
    let said = &one.dose;
    let known = held
        .iter()
        .any(|dose| of_one_number(dose, said) && dose.content == said.content);
    if known || !one.numbered || !said.is_dated() {
        return None;
    }
    let dose = held
        .iter_mut()
        .find(|dose| dose.number.is_none() && dose.content == said.content)?;
    dose.number.clone_from(&said.number);
    Some(dose)
}

/// Returns what tells that `said`, of the vaccine and day of `held`, is that one.
///
/// Two times of one day tell no more than a time that is missing: a sender can
/// write another one, or the same one to the second. One that is given is never
/// the one that was refused before.
fn sign(held: &Dose, said: &Dose) -> Option<Sign> {
    if !of_one_day(held, said) || (said.given && !held.given) {
        None
    } else if of_one_number(held, said) {
        Some(Sign::Number)
    } else {
        let numbered = held.number.is_some() && said.number.is_some();
        let alike = held.lot.is_some() && held.lot == said.lot && held.time == said.time;
        (!numbered && alike && held.told == said.told).then_some(Sign::Dose)
    }
}

/// Returns why `said`, which is stored, may be `held` all the same.
fn doubt(held: &Dose, said: &Dose) -> Option<Doubt> {
    if of_one_day(held, said) {
        (held.given || !said.given).then_some(if held.told == said.told {
            Doubt::Day
        } else {
            Doubt::Told
        })
    } else if may_be_of_one_day(held, said) {
        (held.given || !said.given).then_some(Doubt::Undated)
    } else {
        // The number of one that was not given names no single one.
        (of_one_number(held, said) && held.given && said.given).then_some(Doubt::Number)
    }
}

/// Returns what `held`, the vaccinations of the patient, says of `one` of the
/// vaccinations of `message`: the first line that holds for one of them.
///
/// | A vaccination of the record | `one` is |
/// |---|---|
/// | says the same, under no two numbers | held |
/// | says the same without a day, under the same number | held |
/// | says the same without a day and without a number | held, as many times as the record has it |
/// | has its number, vaccine and day | that one, corrected |
/// | is the only given one of its number | that one, corrected |
/// | has its vaccine, lot and time, and one of the two has no number | that one, corrected |
/// | has its vaccine and day, or its number, and the message does not repeat it | stored, with a doubt |
/// | has its vaccine, and one of the two names no day that tells them apart | stored, with a doubt |
/// | is none of these | new |
///
/// The number is the order number (ORC-3). Some senders give one to several
/// vaccinations, and all that were not given `9999`, as the guide of the CDC has
/// it. So one that stands is not the one corrected when the message says it again,
/// and a number the message gives to several names no single one. One that stands
/// without a number is one of the message's numbered ones, and never two: it takes the
/// first number that comes for it (`take_number`).
///
/// Two that name no day can be two all the same, so they are one only under one
/// number, which `9999` is not. One that names no day and stands beside another of
/// its vaccine in the message, which does name one, is stored with a doubt too.
///
/// # Errors
///
/// Returns [`Changed`] for one the record holds with other content.
pub fn judge(held: &[Dose], one: &Said, message: &[Said]) -> Result<Known, Changed> {
    let said = &one.dose;
    let exact = |one: &Dose| {
        one.number.is_some()
            && held
                .iter()
                .any(|dose| dose.number == one.number && dose.content == one.content)
    };
    let before = message
        .iter()
        .filter(|other| other.sequence < one.sequence)
        .filter(|other| {
            if is_counted(said) {
                same(&other.dose, said)
            } else {
                of_two_numbers(&other.dose, said)
                    && other.dose.content == said.content
                    && !exact(&other.dose)
            }
        })
        .count();
    if exact(said) || held.iter().filter(|dose| same(dose, said)).count() > before {
        return Ok(Known::Held);
    }
    let given = |dose: &Dose| dose.given && said.given && of_one_number(dose, said);
    let single =
        !shares_its_number(one, message) && held.iter().filter(|dose| given(dose)).count() == 1;
    let corrected = held
        .iter()
        .filter_map(|dose| {
            let stands = || message.iter().any(|other| same(dose, &other.dose));
            let sign = sign(dose, said)
                .filter(|_sign| !stands())
                .or_else(|| (single && given(dose)).then_some(Sign::Number))?;
            Some((sign, of_two_lots(dose, said), dose))
        })
        .min_by_key(|(sign, two_lots, _)| (*sign, *two_lots));
    if let Some((why, _, dose)) = corrected {
        return Err(Changed {
            why,
            immunization: dose.immunization.clone(),
        });
    }
    let repeated = |dose: &Dose| {
        message
            .iter()
            .filter(|other| other.dose != *said)
            .any(|other| same(dose, &other.dose) || sign(dose, &other.dose).is_some())
    };
    let beside = message
        .iter()
        .filter(|other| other.dose.is_dated() && !said.is_dated())
        .filter_map(|other| doubt(&other.dose, said))
        .filter(|doubt| *doubt == Doubt::Undated);
    let doubt = held
        .iter()
        .filter_map(|dose| Some((dose, doubt(dose, said)?)))
        .filter(|(dose, doubt)| *doubt == Doubt::Undated || !repeated(dose))
        .map(|(_, doubt)| doubt)
        .chain(beside)
        .min();
    Ok(doubt.map_or(Known::New, Known::Unsure))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::parse::lex::lex;
    use fhir_types::codec::Value;

    use super::{
        Doubt, Known, Said, Sign, doses, is_said_twice, judge, shares_its_number, take_number,
    };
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
            from_history(one("V-1", "141", AT, "LOT-1")),
            from_history(one("V-1", "133", "20261205", "")),
        ] {
            assert_eq!(Err(Sign::Number), judged(&held, &other, &[&other]));
        }
    }

    #[test]
    fn a_second_dose_of_one_lot_beside_the_one_that_stands_is_another() {
        let first = one("V-1", "141", AT, "LOT-1");
        let mut second = first.clone();
        second.dose.content = Digest::of(b"another arm");
        second.sequence = 2;
        for number in [true, false] {
            let mut pair = [first.clone(), second.clone()];
            for one in &mut pair {
                one.dose.number = one.dose.number.take().filter(|_| number);
            }
            let [first, second] = &pair;
            for message in [[first, second], [second, first]] {
                let held = held(&[first]);
                assert_eq!(Ok(Known::Held), judged(&held, first, &message));
                assert_eq!(Ok(Known::New), judged(&held, second, &message));
            }
        }
    }

    #[test]
    fn two_doses_numbered_later_are_two_beside_the_one_without_a_number() {
        let numbered = [
            one("V-1", "141", AT, "LOT-1"),
            Said {
                sequence: 2,
                ..one("V-2", "141", AT, "LOT-1")
            },
        ];
        for last in [0, 1] {
            let mut list = numbered.clone();
            list.rotate_left(last);
            for (place, one) in (1_usize..).zip(&mut list) {
                one.sequence = place;
            }
            let bare = one("", "141", AT, "LOT-1");
            assert_eq!(
                vec![Ok(Known::Held), Ok(Known::New)],
                each(std::slice::from_ref(&bare), &list)
            );
            for stored in &list {
                assert_eq!(
                    vec![Ok(Known::Held); 2],
                    each(&[bare.clone(), stored.clone()], &list),
                    "the list again adds nothing"
                );
            }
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
        let corrected = one("V-1", "20", AT, "LOT-1");
        for said in [&corrected, &other] {
            assert_eq!(
                Ok(Known::Unsure(Doubt::Number)),
                judged(&held, said, &[&corrected, &other]),
                "the message does not say again the one that stands"
            );
        }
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
        for (told, seen) in [("P-1", "V-1"), ("", "V-1"), ("", "")] {
            let told = from_history(one(told, "141", "20261204", ""));
            let seen = one(seen, "141", AT, "LOT-1");
            let both = Ok(Known::Unsure(Doubt::Told));
            assert_eq!(both, judged(&held(&[&told]), &seen, &[&seen]));
            assert_eq!(both, judged(&held(&[&seen]), &told, &[&told]));
            assert_eq!(
                Ok(Known::New),
                judged(&held(&[&told]), &seen, &[&told, &seen]),
                "the sender says that they are two"
            );
            let later = one("V-1", "141", "20261205", "");
            assert_eq!(Ok(Known::New), judged(&held(&[&told]), &later, &[&later]));
        }
    }

    #[test]
    fn without_a_number_the_vaccine_the_lot_and_the_time_tell() {
        let held = held(&[&one("", "141", AT, "LOT-1")]);
        for (other, expected) in [
            (one("", "141", AT, "LOT-2"), Known::Unsure(Doubt::Day)),
            (one("", "133", AT, "LOT-1"), Known::New),
            (one("", "141", "20261205080000+0100", "LOT-1"), Known::New),
            (
                one("", "141", "20261204080500+0100", "LOT-1"),
                Known::Unsure(Doubt::Day),
            ),
            (
                one("", "141", "202612040800+0100", "LOT-1"),
                Known::Unsure(Doubt::Day),
            ),
            (one("", "141", AT, ""), Known::Unsure(Doubt::Day)),
            (
                one("", "141", "20261204", "LOT-1"),
                Known::Unsure(Doubt::Day),
            ),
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
            Ok(Known::Unsure(Doubt::Day)),
            judged(&held, &numbered, &[&numbered]),
            "two numbers on one vaccine and day"
        );
        let first = one("V-1", "141", AT, "LOT-1");
        assert_eq!(
            Ok(Known::New),
            judged(&held, &numbered, &[&first, &numbered]),
            "the message says both"
        );
    }

    /// The vaccinations of one list, each an ORC-3 and an RXA-3 of the vaccine 08.
    fn list(doses: &[(&str, &str)]) -> Vec<Said> {
        let segments: Vec<String> = doses
            .iter()
            .flat_map(|(number, time)| {
                [
                    format!("ORC|RE||{number}"),
                    format!("RXA|0|1|{time}||08^^CVX|0.5"),
                ]
            })
            .collect();
        said(&segments.iter().map(String::as_str).collect::<Vec<_>>())
    }

    /// What the vaccinations `held` say of each of `message`.
    fn each(held: &[Said], message: &[Said]) -> Vec<Result<Known, Sign>> {
        let held: Vec<Dose> = held.iter().map(|one| one.dose.clone()).collect();
        message
            .iter()
            .map(|one| judge(&held, one, message).map_err(|changed| changed.why))
            .collect()
    }

    #[test]
    fn the_first_number_that_comes_is_taken_by_the_one_that_has_none() {
        let bare = one("", "141", AT, "LOT-1");
        let mut held = held(&[&bare]);
        let [first, second] = ["V-1", "V-2"].map(|number| one(number, "141", AT, "LOT-1"));
        let other = one("V-3", "141", AT, "LOT-2");
        for taken in [&bare, &other, &one("9999", "141", AT, "LOT-1")] {
            assert_eq!(None, take_number(&mut held, taken), "{taken:?}");
        }
        assert!(take_number(&mut held, &first).is_some());
        assert_eq!(None, take_number(&mut held, &first), "it has it");
        assert_eq!(None, take_number(&mut held, &second), "none is left");
        assert_eq!(Ok(Known::Held), judged(&held, &first, &[&first]));
        assert_eq!(
            Ok(Known::Unsure(Doubt::Day)),
            judged(&held, &second, &[&second]),
            "the second one is stored"
        );
        assert_eq!(Ok(Known::New), judged(&held, &second, &[&first, &second]));
        assert_eq!(Ok(Known::Held), judged(&held, &bare, &[&bare]));
    }

    #[test]
    fn one_without_a_number_beside_the_same_with_one_is_said_twice() {
        for numbers in [["", "V-1"], ["V-1", ""]] {
            let both = list(&numbers.map(|number| (number, "20261204")));
            let twice = both.iter().map(|one| is_said_twice(one, &both));
            let bare = numbers.map(str::is_empty);
            assert_eq!(Vec::from(bare), twice.collect::<Vec<_>>());
        }
        let two = list(&[("V-1", "20261204"), ("V-2", "20261204")]);
        assert!(!two.iter().any(|one| is_said_twice(one, &two)));
    }

    #[test]
    fn vaccinations_without_a_day_are_told_by_how_many_there_are() {
        let unsure = Ok(Known::Unsure(Doubt::Undated));
        for time in ["", "2019", "201905"] {
            for number in ["", "9999"] {
                let two = list(&[(number, time); 2]);
                assert_eq!(vec![Ok(Known::New); 2], each(&[], &two), "{time}");
                assert!(!is_said_twice(&two[1], &two));
                assert_eq!(vec![Ok(Known::Held); 2], each(&two, &two), "{time}");
                let three = list(&[(number, time); 3]);
                assert_eq!(
                    vec![Ok(Known::Held), Ok(Known::Held), unsure],
                    each(&two, &three),
                    "{time}: one more than the record has"
                );
            }
        }
    }

    #[test]
    fn vaccinations_without_a_day_are_one_under_one_number() {
        let two = list(&[("V-1", ""), ("V-1", "")]);
        assert!(is_said_twice(&two[1], &two));
        assert_eq!(vec![Ok(Known::Held); 2], each(&two[..1], &two));
        let unsure = Ok(Known::Unsure(Doubt::Undated));
        for number in ["V-2", ""] {
            assert_eq!(vec![unsure], each(&two[..1], &list(&[(number, "")])));
        }
    }

    #[test]
    fn one_without_a_day_beside_one_that_names_it_is_never_settled() {
        let unsure = Ok(Known::Unsure(Doubt::Undated));
        for (undated, dated, expected) in [
            ("", "20190504", unsure),
            ("2019", "20190504", unsure),
            ("201905", "20190504", unsure),
            ("", "2019", unsure),
            ("2018", "20190504", Ok(Known::New)),
            ("201904", "20190504", Ok(Known::New)),
        ] {
            let (undated, dated) = (list(&[("", undated)]), list(&[("", dated)]));
            assert_eq!(vec![expected], each(&undated, &dated));
            assert_eq!(vec![expected], each(&dated, &undated));
        }
        let both = list(&[("", "20190504"), ("", "")]);
        assert_eq!(vec![Ok(Known::New), unsure], each(&[], &both));
        assert_eq!(vec![Ok(Known::Held), unsure], each(&both[..1], &both));
        assert_eq!(vec![Ok(Known::Held); 2], each(&both, &both));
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
