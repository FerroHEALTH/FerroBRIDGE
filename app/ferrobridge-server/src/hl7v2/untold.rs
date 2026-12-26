// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a message says that is not in the record, for its sender.
//!
//! An `AA` says that the message is taken (HL7 v2.5.1 §2.9.2.2), so what of it
//! no composition holds is named beside it as a warning. The compositions are
//! asked for what they hold, so a segment nobody thought of is named too. What
//! is not named, and why, is in the lists here and in the book. No specification
//! governs this: our own design.

use std::collections::{BTreeMap, BTreeSet};

use ferrobridge_hl7v2::map::carried::Carried;
use ferrobridge_hl7v2::parse::{Field, Location, Message, Segment};
use fhirconnect::engine::origin::OriginalContent;

use crate::facade::ingest::arrived::Arrived;
use crate::hl7v2::beside::{FORMALISM, written};

/// The segments that are of the message and say nothing of the patient's care.
const ENVELOPE: [&str; 9] = [
    "MSH", "SFT", "UAC", "EVN", "MSA", "ERR", "DSC", "ADD", "MRG",
];

/// The segments that say who the patient, the relatives and the payers are.
/// The patient index keeps the patient, and of the others only the fields in
/// [`CARE`] are named.
const ADMINISTRATIVE: [&str; 11] = [
    "PID", "PD1", "NK1", "GT1", "IN1", "IN2", "IN3", "ACC", "UB1", "UB2", "BLG",
];

/// The segments of the visit.
const VISIT: [&str; 2] = ["PV1", "PV2"];

/// The segments of an order and its specimen, of which the record holds the
/// numbers and the times in more places than one resource.
const ORDER: [&str; 2] = ["OBR", "SPM"];

/// The fields that touch the care or the privacy of the patient, by the
/// definitions of HL7 v2.5.1 chapters 3 and 6. They are named wherever they
/// stand, also in a message that only repeats its visit.
const CARE: [(&str, &[usize]); 5] = [
    ("PV1", &[15, 16, 36, 38]),
    (
        "PV2",
        &[
            3, 4, 12, 14, 15, 21, 22, 27, 29, 33, 37, 39, 40, 41, 42, 43, 44, 45, 49, 50,
        ],
    ),
    ("PD1", &[1, 2, 6, 7, 8, 11, 12, 13, 15, 18, 22]),
    ("NK1", &[17]),
    ("IN1", &[27]),
];

/// The fields of [`CARE`] whose `N` is "normal access" (HL7 table 0136).
const NORMAL_ACCESS: [(&str, usize); 2] = [("PD1", 12), ("PV2", 22)];

/// The fields of a visit the composition of the visit is made from
/// ([`super::visit`]): the class, the place, the admission type, the doctors, the
/// number, the servicing facility, the times and the reason.
const READ: [(&str, &[usize]); 2] = [("PV1", &[2, 3, 4, 7, 8, 9, 19, 39, 44, 45]), ("PV2", &[3])];

/// The fields of a visit that number a segment or are about beds and bills.
const BILLING: [(&str, &[usize]); 2] = [
    (
        "PV1",
        &[
            1, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 40, 41, 46, 47, 48,
            49, 51,
        ],
    ),
    ("PV2", &[16, 18, 19, 30, 32]),
];

/// What the sender is told of a segment no mapping takes.
const NO_PLACE: &str = "this part of the message is not in the record: no mapping stores it";

/// What the sender is told of a result line that is not stored.
const NO_RESULT: &str = "this test is not in the record: it has no value yet, or a status that is not stored, so nothing shows that a result is still to come";

/// What the sender is told of a reference range that is not stored.
const NO_RANGE: &str = "the reference range of this result is not in the record";

/// What the sender is told of the fields without a place.
const NO_FIELD: &str = "these fields are not in the record as data";

/// What the sender is told of the fields of a visit that is stored.
const AS_SENT: &str = "these fields are not in the record as data: the visit keeps its PV1 and PV2 as they were sent, where no query finds them";

/// What the sender is told of a discharge disposition without a death.
const MAYBE_DEATH: &str = "the discharge disposition is not in the record as data. If it says that the patient died, the record does not show the death: state it in PID-29 and PID-30";

/// What the sender is told of a death outside a message about the patient.
const DEATH: &str = "that the patient died is not in the record: send it in an ADT message";

/// What the message says of a visit, and who keeps it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Visit {
    /// The message only names the visit, or a mapping of the site's own takes it.
    #[default]
    Named,
    /// The message writes the visit, whose composition keeps PV1 and PV2 as sent.
    Written,
    /// The answer says that the visit is not stored, or the visit is withdrawn.
    Answered,
}

/// What the answer tells beside what the record holds.
#[derive(Debug, Clone, Default)]
pub struct About {
    /// The elements each field was written to.
    pub carried: Vec<Carried>,
    /// What became of the visit.
    pub visit: Visit,
    /// Whether the patient index or the visit is told of a death.
    pub is_death_told: bool,
    /// The segments the answer names already, each with its place among those of
    /// its id.
    pub told: BTreeSet<(String, usize)>,
}

/// Places of the message that are not in the record, and why.
pub type Aside = (Vec<Location>, &'static str);

/// Whether `list` has `field` of `segment`.
fn lists(list: &[(&str, &[usize])], segment: &str, field: usize) -> bool {
    list.iter()
        .any(|(id, fields)| *id == segment && fields.contains(&field))
}

/// Returns PV1 and PV2 of `message` as they were sent, when one has a field the
/// composition of a visit has no place for.
#[must_use]
pub fn as_sent(message: &Message) -> Option<OriginalContent> {
    let visit = || {
        let segments = message.segments().iter();
        segments.filter(|segment| VISIT.contains(&segment.id()))
    };
    let is_open =
        |segment: &Segment| valued(segment).any(|field| !lists(&READ, segment.id(), field));
    visit().any(is_open).then(|| {
        let separator = message.delimiters().field;
        let lines: Vec<String> = visit().map(|one| written(one, separator)).collect();
        OriginalContent {
            text: lines.join("\r"),
            formalism: String::from(FORMALISM),
        }
    })
}

/// Returns the position of each valued field of `segment` but the first, which
/// numbers it.
fn valued(segment: &Segment) -> impl Iterator<Item = usize> {
    (1_usize..)
        .zip(segment.fields())
        .skip(1)
        .filter(|(_, field)| field.is_valued() && field.written() != "\"\"")
        .map(|(position, _)| position)
}

/// Whether the order (OBR) at `index` of `message` has result lines, each of which is
/// asked for itself.
fn has_results(message: &Message, index: usize) -> bool {
    let after = message.segments().iter().skip(index.saturating_add(1));
    after
        .take_while(|segment| segment.id() != "OBR")
        .any(|segment| segment.id() == "OBX")
}

/// Returns what of `message` the compositions do not hold, by what `arrived`
/// says of them: one item for each reason, with every place it is about.
#[must_use]
pub fn untold(message: &Message, about: &About, arrived: &Arrived) -> Vec<Aside> {
    let mut asides: BTreeMap<&'static str, Vec<Location>> = BTreeMap::new();
    let mut sequences: BTreeMap<&str, usize> = BTreeMap::new();
    let is_document = message.message_type(1) == Some("MDM");
    let is_dead = message.segments().iter().any(|segment| {
        segment.id() == "PID"
            && (segment.field(29).is_some_and(Field::is_valued)
                || segment.field(30).is_some_and(|field| {
                    field.is_valued() && !["N", "\"\""].contains(&field.written())
                }))
    });
    for (index, segment) in message.segments().iter().enumerate() {
        let id = segment.id();
        let sequence = sequences.entry(id).or_default();
        *sequence = sequence.saturating_add(1);
        let sequence = *sequence;
        // The parts of a document are held against the record one by one before it is stored.
        if ENVELOPE.contains(&id)
            || id == "ORC"
            || (id == "OBR" && has_results(message, index))
            || (is_document && ["TXA", "OBX", "NTE"].contains(&id))
            || about.told.contains(&(id.to_owned(), sequence))
        {
            continue;
        }
        let place = Location::segment(id, sequence);
        let written = || {
            let carried = about.carried.iter();
            carried.filter(|one| one.segment == id && one.sequence == sequence)
        };
        let holds = |field: usize| {
            written()
                .any(|one| one.field == field && arrived.holds_element(&one.full_url, &one.path))
        };
        let mut tell = |why, at| asides.entry(why).or_default().push(at);
        if id == "PID" {
            if is_dead && !about.is_death_told {
                let field = if segment.field(29).is_some_and(Field::is_valued) {
                    29
                } else {
                    30
                };
                tell(DEATH, place.with_field(field));
            }
            continue;
        }
        if VISIT.contains(&id) || ADMINISTRATIVE.contains(&id) {
            let is_written = about.visit == Visit::Written && VISIT.contains(&id);
            if about.visit == Visit::Answered && VISIT.contains(&id) {
                continue;
            }
            for field in valued(segment) {
                let is_normal = NORMAL_ACCESS.contains(&(id, field))
                    && segment
                        .field(field)
                        .is_some_and(|field| field.written() == "N");
                let is_asked = if is_written {
                    !lists(&READ, id, field) && !lists(&BILLING, id, field)
                } else {
                    lists(&CARE, id, field)
                };
                if !is_asked || is_normal || holds(field) {
                    continue;
                }
                let why = match (id, field) {
                    ("PV1", 36) if !is_dead => MAYBE_DEATH,
                    _ if is_written => AS_SENT,
                    _ => NO_FIELD,
                };
                tell(why, place.clone().with_field(field));
            }
            continue;
        }
        if valued(segment).next().is_none() {
            continue;
        }
        let is_held = if ORDER.contains(&id) {
            arrived.has_settled() || written().any(|one| arrived.holds(&one.full_url))
        } else {
            written().any(|one| arrived.holds_element(&one.full_url, &one.path))
        };
        if !is_held {
            tell(if id == "OBX" { NO_RESULT } else { NO_PLACE }, place);
        } else if id == "OBX" && segment.field(7).is_some_and(Field::is_valued) {
            // The run says a range that every answer shares once, on the result itself.
            let is_stored = written().filter(|one| one.field == 7).any(|one| {
                let whole = one.path.replacen(".component.", ".", 1);
                arrived.holds_element(&one.full_url, &one.path)
                    || arrived.holds_element(&one.full_url, &whole)
            });
            if !is_stored {
                tell(NO_RANGE, place.with_field(7));
            }
        }
    }
    asides.into_iter().map(|(why, at)| (at, why)).collect()
}

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::inbound::{Received, receive};
    use ferrobridge_hl7v2::parse::structure::structure_for;

    use super::{About, Arrived, NO_PLACE, NO_RESULT, Visit, untold};
    use crate::hl7v2::stamped::Stamped;

    /// Returns the places of `segments` in a message of `event` that are told, with
    /// the reason, when the record holds nothing of them.
    fn told(event: &str, segments: &str, about: &About) -> Vec<(Vec<String>, &'static str)> {
        let text = format!(
            "MSH|^~\\&|APP|NORTHLAB|EHR|SOUTHCLINIC|20260925090000||{event}|M-1|P|2.5.1\r{segments}\r"
        );
        let stamped = Stamped::now();
        let charset = ferrobridge_hl7v2::decode::Charset::Ascii;
        let received = receive(text.as_bytes(), charset, structure_for, stamped.stamp());
        let Received::Parsed(inbound) = received else {
            panic!("a message the parser takes");
        };
        untold(inbound.parsed().message(), about, &Arrived::default())
            .into_iter()
            .map(|(at, why)| (at.iter().map(|at| at.erl('^')).collect(), why))
            .collect()
    }

    const PATIENT: &str = "EVN||20260925090000\rPID|1||1^^^NORTHLAB^MR||Synthetic^Sam";

    #[test]
    fn a_segment_nothing_takes_is_told_once_with_every_place() {
        let segments = format!("{PATIENT}\rPV1|1|I\rAL1|1||^Synthetic one\rAL1|2||^Synthetic two");
        assert_eq!(
            vec![(vec![String::from("AL1^1"), String::from("AL1^2")], NO_PLACE)],
            told("ADT^A01^ADT_A01", &segments, &About::default())
        );
    }

    #[test]
    fn a_pending_test_is_told() {
        let segments = "PID|1||1^^^NORTHLAB^MR||Synthetic^Sam\rOBR|1||F-1|P^Panel^L\rOBX|1|NM|T^Test^L||||||||I";
        let found = told("ORU^R01^ORU_R01", segments, &About::default());
        assert!(
            found.contains(&(vec![String::from("OBX^1")], NO_RESULT)),
            "{found:?}"
        );
    }

    #[test]
    fn beds_bills_and_normal_access_are_not_told() {
        // PV1-20 is the financial class, PV2-22 the protection of the visit.
        let segments = format!(
            "{PATIENT}\rPV1|1|I{}SELF\rPV2{}N",
            "|".repeat(18),
            "|".repeat(22)
        );
        let about = About {
            visit: Visit::Written,
            ..About::default()
        };
        let found = told("ADT^A01^ADT_A01", &segments, &about);
        assert_eq!(0, found.len(), "{found:?}");
    }
}
