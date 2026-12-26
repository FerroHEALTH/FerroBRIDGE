// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a message says that is not in the record, for its sender.
//!
//! An `AA` says that the message is taken (HL7 v2.5.1 §2.9.2.2), so what of it
//! no composition holds is named beside it as a warning. The compositions are
//! asked for what they hold, so a segment nobody thought of is named too. What
//! is not named, and why, is in the lists here and in the book. No specification
//! governs this: our own design.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use ferrobridge_hl7v2::map::carried::Carried;
use ferrobridge_hl7v2::parse::{Field, Location, Message, Segment};
use fhirconnect::engine::origin::OriginalContent;

use crate::facade::ingest::arrived::Arrived;
use crate::hl7v2::beside::{FORMALISM, written};
use crate::hl7v2::known::open::Open;
use crate::hl7v2::labels;

/// The segments that are of the message and say nothing of the patient's care.
const ENVELOPE: [&str; 9] = [
    "MSH", "SFT", "UAC", "EVN", "MSA", "ERR", "DSC", "ADD", "MRG",
];

/// The segments that say who the patient, the relatives and the payers are.
/// The patient index keeps the patient, and of the others only the fields in
/// [`CARE`] are named.
const ADMINISTRATIVE: [&str; 10] = [
    "PID", "PD1", "NK1", "GT1", "IN1", "IN2", "IN3", "UB1", "UB2", "BLG",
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
            3, 4, 12, 14, 15, 21, 27, 29, 33, 37, 39, 40, 41, 42, 43, 44, 45, 49, 50,
        ],
    ),
    ("PD1", &[1, 2, 6, 7, 8, 11, 13, 15, 18, 22]),
    ("NK1", &[17]),
    ("IN1", &[27]),
];

/// The fields of an order and its specimen that change how a result is read, by
/// HL7 v2.5.1 §7.4.1 and §7.4.3: the danger code, the clinical information, the
/// reason and the collector's comment, and of a specimen its description, its
/// risk, whether it is there, why it was rejected and its condition. They are asked
/// for one by one, since the rest of the segment can stand without them.
const OF_A_RESULT: [(&str, &[usize]); 2] =
    [("OBR", &[12, 13, 31, 39]), ("SPM", &[14, 16, 20, 21, 24])];

/// The value that says nothing out of the ordinary (HL7 table 0136): a specimen
/// that is there.
const ORDINARY: [(&str, usize, &str); 1] = [("SPM", 20, "Y")];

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
    ("PV2", &[1, 16, 18, 19, 30, 32]),
];

/// Why a place of the message is not in the record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Why {
    /// A field that restricts who may see the content (the module `labels`).
    Restriction,
    /// A segment no mapping takes.
    Segment,
    /// A result line that is not stored.
    Result,
    /// The reference range of a result that is stored.
    Range,
    /// A field without a place.
    Field,
    /// A field of a visit that is stored.
    AsSent,
    /// A discharge disposition without a death.
    Disposition,
    /// A death outside a message about the patient.
    Death,
    /// A PID-30 that is neither `Y` nor `N`.
    DeathUnread,
    /// A death of an accident, which PID does not tell.
    DeathOfAccident,
}

impl Why {
    /// Returns what the sender is told.
    #[must_use]
    pub const fn text(self) -> &'static str {
        match self {
            Self::Restriction => labels::UNRESTRICTED,
            Self::Segment => "this part of the message is not in the record: no mapping stores it",
            Self::Result => {
                "this test is not in the record: it has no value yet, or a status that is not stored, so nothing shows that a result is still to come"
            }
            Self::Range => "the reference range of this result is not in the record",
            Self::Field => "these fields are not in the record as data",
            Self::AsSent => {
                "these fields are not in the record as data: the visit keeps its PV1 and PV2 as they were sent, where no query finds them"
            }
            Self::Disposition => {
                "the discharge disposition is not in the record as data. If it says that the patient died, the record does not show the death: state it in PID-29 and PID-30"
            }
            Self::Death => "that the patient died is not in the record: send it in an ADT message",
            Self::DeathUnread => {
                "what this says of the death of the patient is not in the record: it is neither Y nor N"
            }
            Self::DeathOfAccident => {
                "that the patient died in an accident is not in the record: state the death in PID-29 and PID-30"
            }
        }
    }

    /// Returns the reason code a person finds it under in the failures queue, `None`
    /// for what the record keeps as it was sent.
    const fn code(self) -> Option<&'static str> {
        match self {
            Self::Restriction => Some("restriction-not-kept"),
            Self::Segment => Some("segment-not-in-record"),
            Self::Result => Some("result-not-in-record"),
            Self::Range => Some("range-not-in-record"),
            Self::Field => Some("field-not-in-record"),
            Self::Disposition => Some("disposition-not-in-record"),
            Self::Death | Self::DeathUnread | Self::DeathOfAccident => Some("death-not-in-record"),
            Self::AsSent => None,
        }
    }
}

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
pub type Aside = (Vec<Location>, Why);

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

/// Whether the first field of the segments named `id` numbers them and says nothing:
/// a sequence id (`SI`) in the HL7 v2 definitions.
// NOTE: HL7 v2+ has another type for the first field of the rest, such as ACC-1, the time of an
// accident, PD1-1, the living dependency, and PV2-1, the pending location.
fn is_numbered(id: &str) -> bool {
    hl7v2_types::segment::find(id)
        .and_then(|definition| definition.fields.first())
        .and_then(|first| first.data_type)
        .is_some_and(|kind| kind.code() == "SI")
}

/// Returns the position of each valued field of `segment` but its set id.
fn valued(segment: &Segment) -> impl Iterator<Item = usize> {
    let numbers = usize::from(is_numbered(segment.id()));
    (1_usize..)
        .zip(segment.fields())
        .skip(numbers)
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

/// Whether `segment`, a PID, says that the patient died.
// NOTE: HL7 v2.4 §3.4.2.30: "N the patient is not deceased", which also ends a death whose
// time PID-29 repeats.
fn says_death(segment: &Segment) -> bool {
    let states = |value: &str| segment.text(30) == Some(value);
    segment.id() == "PID"
        && !states("N")
        && (states("Y") || segment.field(29).is_some_and(Field::is_valued))
}

/// One segment of the message, held against the record.
struct Asked<'a> {
    /// The segment.
    segment: &'a Segment,
    /// Its place among those of its id, from 1.
    sequence: usize,
    /// What the answer tells beside what the record holds.
    about: &'a About,
    /// What the compositions hold.
    arrived: &'a Arrived,
    /// Whether the message tells the death of the patient.
    is_dead: bool,
}

impl<'a> Asked<'a> {
    /// Returns the place of `field`.
    fn at(&self, field: usize) -> Location {
        self.whole().with_field(field)
    }

    /// Returns the place of the segment.
    fn whole(&self) -> Location {
        Location::segment(self.segment.id(), self.sequence)
    }

    /// Returns the elements the segment was written to.
    fn written(&self) -> impl Iterator<Item = &'a Carried> {
        let (id, sequence) = (self.segment.id(), self.sequence);
        (self.about.carried.iter()).filter(move |one| one.segment == id && one.sequence == sequence)
    }

    /// Whether the record holds something of `field`.
    fn holds(&self, field: usize) -> bool {
        self.written()
            .any(|one| one.field == field && self.arrived.holds_element(&one.full_url, &one.path))
    }

    /// Whether `field` says nothing out of the ordinary.
    fn is_ordinary(&self, field: usize) -> bool {
        let value = self.segment.field(field).map(Field::written);
        ORDINARY.iter().any(|(id, position, ordinary)| {
            *id == self.segment.id() && *position == field && value == Some(*ordinary)
        })
    }

    /// Returns the fields of `list` that the record does not hold.
    fn missing(&self, list: &[(&str, &[usize])]) -> Vec<(Why, Location)> {
        valued(self.segment)
            .filter(|field| lists(list, self.segment.id(), *field))
            .filter(|field| !self.is_ordinary(*field) && !self.holds(*field))
            .map(|field| (Why::Field, self.at(field)))
            .collect()
    }

    /// Returns what a PID says of a death that is not in the record.
    fn of_the_patient(&self) -> Vec<(Why, Location)> {
        let mut told = Vec::new();
        if self.is_dead && !self.about.is_death_told {
            let is_timed = self.segment.field(29).is_some_and(Field::is_valued);
            told.push((Why::Death, self.at(if is_timed { 29 } else { 30 })));
        }
        let indicator = self.segment.field(30).filter(|field| field.is_valued());
        if indicator.is_some_and(|field| !["Y", "N", "\"\""].contains(&field.written())) {
            told.push((Why::DeathUnread, self.at(30)));
        }
        told
    }

    /// Returns the fields of a segment of the visit, or of one about who the
    /// patient, the relatives and the payers are, that are to be told.
    fn of_the_visit(&self) -> Vec<(Why, Location)> {
        let id = self.segment.id();
        let is_visit = VISIT.contains(&id);
        if is_visit && self.about.visit == Visit::Answered {
            return Vec::new();
        }
        let is_written = is_visit && self.about.visit == Visit::Written;
        valued(self.segment)
            .filter(|field| !labels::is_about_access(id, *field))
            .filter(|field| {
                if is_written {
                    !lists(&READ, id, *field) && !lists(&BILLING, id, *field)
                } else {
                    lists(&CARE, id, *field)
                }
            })
            .filter(|field| !self.is_ordinary(*field) && !self.holds(*field))
            .map(|field| {
                let why = match (id, field) {
                    ("PV1", 36) if !self.is_dead => Why::Disposition,
                    _ if is_written => Why::AsSent,
                    _ => Why::Field,
                };
                (why, self.at(field))
            })
            .collect()
    }

    /// Returns what of any other segment is not in the record: the whole of it, or
    /// the fields of it that are asked for one by one.
    fn of_the_care(&self) -> Vec<(Why, Location)> {
        let id = self.segment.id();
        let mut told = Vec::new();
        if id == "ACC" && self.segment.text(6) == Some("Y") && !self.is_dead {
            told.push((Why::DeathOfAccident, self.at(6)));
        }
        if valued(self.segment).next().is_none() {
            return told;
        }
        let is_held = if ORDER.contains(&id) {
            self.arrived.has_settled()
                || self.written().any(|one| self.arrived.holds(&one.full_url))
        } else {
            (self.written()).any(|one| self.arrived.holds_element(&one.full_url, &one.path))
        };
        if !is_held {
            let why = if id == "OBX" {
                Why::Result
            } else {
                Why::Segment
            };
            told.push((why, self.whole()));
            return told;
        }
        told.extend(self.missing(&OF_A_RESULT));
        if id == "OBX" && self.segment.field(7).is_some_and(Field::is_valued) {
            // The run says a range that every answer shares once, on the result itself.
            let is_stored = self.written().filter(|one| one.field == 7).any(|one| {
                let whole = one.path.replacen(".component.", ".", 1);
                self.arrived.holds_element(&one.full_url, &one.path)
                    || self.arrived.holds_element(&one.full_url, &whole)
            });
            if !is_stored {
                told.push((Why::Range, self.at(7)));
            }
        }
        told
    }
}

/// Returns what of `message` the compositions do not hold, by what `arrived`
/// says of them: one item for each reason, with every place it is about.
#[must_use]
pub fn untold(message: &Message, about: &About, arrived: &Arrived) -> Vec<Aside> {
    let mut asides: BTreeMap<Why, Vec<Location>> = BTreeMap::new();
    let mut sequences: BTreeMap<&str, usize> = BTreeMap::new();
    let is_document = message.message_type(1) == Some("MDM");
    let is_dead = message.segments().iter().any(says_death);
    for (index, segment) in message.segments().iter().enumerate() {
        let id = segment.id();
        let sequence = sequences.entry(id).or_default();
        *sequence = sequence.saturating_add(1);
        let asked = Asked {
            segment,
            sequence: *sequence,
            about,
            arrived,
            is_dead,
        };
        if let Some(field) = labels::restricting(segment) {
            let restricted = asides.entry(Why::Restriction).or_default();
            restricted.push(asked.at(field));
        }
        let is_told = about.told.contains(&(id.to_owned(), asked.sequence));
        // The parts of a document are held against the record one by one before it is stored.
        let told = if ENVELOPE.contains(&id)
            || ["ORC", "ARV"].contains(&id)
            || (is_document && ["TXA", "OBX", "NTE"].contains(&id))
        {
            Vec::new()
        } else if is_told || (id == "OBR" && has_results(message, index)) {
            asked.missing(&OF_A_RESULT)
        } else if id == "PID" {
            asked.of_the_patient()
        } else if VISIT.contains(&id) || ADMINISTRATIVE.contains(&id) {
            asked.of_the_visit()
        } else {
            asked.of_the_care()
        };
        for (why, at) in told {
            asides.entry(why).or_default().push(at);
        }
    }
    asides.into_iter().map(|(why, at)| (at, why)).collect()
}

/// What the queue says beside the one composition an entry can name.
const EVERY_COMPOSITION: &str = "Every composition of this message is meant, not only the one named: find the others by the message number in their `feeder_audit`";

/// Returns what the failures queue lists of `asides`, which a message of `sender`
/// (MSH-3 and MSH-4) says and the record does not hold.
///
/// There is one item for each segment and kind of reason, the same for every message
/// of the sender, so the queue counts them. It names fields and no value. What the
/// record keeps as it was sent is left out.
///
/// The kind is of the key, since closing one must not hide another: a site that
/// needs no reference ranges still sees that a result is pending. For the same reason
/// each field without a place is an item of its own, so closing a specimen's
/// description leaves its condition open, and each death is one of its own by
/// `control`, the message's MSH-10, so none is hidden behind the death of another.
/// So is what restricts who may see the message, one item with every field that says
/// it, naming `composition`, the one the message is stored in.
#[must_use]
pub fn listed(
    asides: &[Aside],
    (application, facility): (&str, &str),
    (control, composition): (&str, Option<&str>),
) -> Vec<Open> {
    let mut open = BTreeMap::new();
    for (places, why) in asides {
        let Some(code) = why.code() else {
            continue;
        };
        if *why == Why::Restriction {
            let named: BTreeSet<String> = (places.iter())
                .filter_map(|at| Some(format!("{}-{}", at.segment, at.field?)))
                .collect();
            let named: Vec<String> = named.into_iter().collect();
            let key = format!("not-in-record/{application}^{facility}/{code}/{control}");
            let reason = format!("{}: {}. {EVERY_COMPOSITION}", named.join(", "), why.text());
            open.insert(key, (code, reason, composition));
            continue;
        }
        let mut fields: BTreeMap<&str, BTreeSet<usize>> = BTreeMap::new();
        for place in places {
            let of_segment = fields.entry(place.segment.as_ref()).or_default();
            of_segment.extend(place.field);
        }
        for (segment, fields) in fields {
            let named: Vec<String> = if fields.is_empty() {
                vec![segment.to_owned()]
            } else {
                fields
                    .iter()
                    .map(|field| format!("{segment}-{field}"))
                    .collect()
            };
            let key = format!("not-in-record/{application}^{facility}/{segment}/{code}");
            let keyed: Vec<(String, String)> = match why {
                Why::Field => named
                    .into_iter()
                    .map(|field| (format!("{key}/{field}"), field))
                    .collect(),
                Why::Death | Why::DeathUnread | Why::DeathOfAccident => {
                    vec![(format!("{key}/{control}"), named.join(", "))]
                }
                _ => vec![(key, named.join(", "))],
            };
            for (key, named) in keyed {
                let reason = format!("{named}: {}", why.text());
                open.entry(key).or_insert((code, reason, None));
            }
        }
    }
    open.into_iter()
        .map(|(key, (code, reason, composition))| Open {
            key,
            code,
            reason: Cow::Owned(reason),
            composition: composition.map(str::to_owned),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use ferrobridge_hl7v2::inbound::{Received, receive};
    use ferrobridge_hl7v2::parse::structure::structure_for;

    use super::{About, Arrived, Visit, Why, listed, untold};
    use crate::hl7v2::stamped::Stamped;

    /// Returns the places of `segments` in a message of `event` that are told, with
    /// the reason, when the record holds nothing of them.
    fn told(event: &str, segments: &str, about: &About) -> Vec<(Vec<String>, Why)> {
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
            vec![(
                vec![String::from("AL1^1"), String::from("AL1^2")],
                Why::Segment
            )],
            told("ADT^A01^ADT_A01", &segments, &About::default())
        );
    }

    #[test]
    fn a_pending_test_is_told() {
        let segments = "PID|1||1^^^NORTHLAB^MR||Synthetic^Sam\rOBR|1||F-1|P^Panel^L\rOBX|1|NM|T^Test^L||||||||I";
        let found = told("ORU^R01^ORU_R01", segments, &About::default());
        assert!(
            found.contains(&(vec![String::from("OBX^1")], Why::Result)),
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

    /// Returns `places` as [`told`] writes them.
    fn at(places: &[&str]) -> Vec<String> {
        places.iter().map(|place| (*place).to_owned()).collect()
    }

    #[test]
    fn a_death_indicator_that_is_neither_yes_nor_no_is_told() {
        let about = About {
            is_death_told: true,
            ..About::default()
        };
        let patient = |indicator: &str| format!("{PATIENT}{}{indicator}\rPV1|1|I", "|".repeat(25));
        for (indicator, expected) in [
            ("J", vec![(at(&["PID^1^30"]), Why::DeathUnread)]),
            ("Y", Vec::new()),
            ("N", Vec::new()),
            ("\"\"", Vec::new()),
        ] {
            let found = told("ADT^A08^ADT_A01", &patient(indicator), &about);
            assert_eq!(expected, found, "{indicator}");
        }
        let found = told("ADT^A08^ADT_A01", &patient("Y"), &About::default());
        assert_eq!(vec![(at(&["PID^1^30"]), Why::Death)], found);
    }

    #[test]
    fn an_unread_death_indicator_leaves_the_question_of_the_disposition() {
        // PV1-36 is the discharge disposition.
        let segments = format!(
            "{PATIENT}{}J\rPV1|1|I{}SYNTHETIC-DISPOSITION",
            "|".repeat(25),
            "|".repeat(34)
        );
        let found = told("ADT^A08^ADT_A01", &segments, &About::default());
        assert!(
            found.contains(&(at(&["PV1^1^36"]), Why::Disposition)),
            "{found:?}"
        );
    }

    #[test]
    fn a_death_in_an_accident_is_told() {
        let segments = format!("{PATIENT}\rPV1|1|I\rACC|20260925080000|||||Y");
        assert_eq!(
            vec![
                (at(&["ACC^1"]), Why::Segment),
                (at(&["ACC^1^6"]), Why::DeathOfAccident),
            ],
            told("ADT^A01^ADT_A01", &segments, &About::default())
        );
    }

    #[test]
    fn a_first_field_that_is_no_set_id_is_told() {
        // PD1-1 is the living dependency, and DG1-1 a set id.
        let segments = format!("{PATIENT}\rPD1|SYNTHETIC-DEPENDENCY\rPV1|1|I\rACC|20260925080000");
        assert_eq!(
            vec![
                (at(&["ACC^1"]), Why::Segment),
                (at(&["PD1^1^1"]), Why::Field),
            ],
            told("ADT^A01^ADT_A01", &segments, &About::default())
        );
        let numbered = format!("{PATIENT}\rPV1|1|I\rDG1|1\rIN3|1");
        let found = told("ADT^A01^ADT_A01", &numbered, &About::default());
        assert_eq!(0, found.len(), "{found:?}");
    }

    #[test]
    fn the_condition_of_a_specimen_and_the_clinical_information_are_told_beside_a_result() {
        // The answer names the specimen already, and the order has a result.
        let about = About {
            told: BTreeSet::from([(String::from("SPM"), 1)]),
            ..About::default()
        };
        let segments = format!(
            "PID|1||1^^^NORTHLAB^MR||Synthetic^Sam\rOBR|1||F-1|P^Panel^L|||||||||SYNTHETIC-INFORMATION\rOBX|1|NM|T^Test^L||5.4||||||F\rSPM|1|S-1{}Y|SYNTHETIC-REASON|||HEM",
            "|".repeat(18)
        );
        let found = told("ORU^R01^ORU_R01", &segments, &about);
        assert!(
            found.contains(&(at(&["OBR^1^13", "SPM^1^21", "SPM^1^24"]), Why::Field)),
            "{found:?}"
        );
    }

    /// Returns what the queue lists of `segments` in the message `control` of `event`,
    /// when the record holds nothing of them.
    fn queued(event: &str, control: &str, segments: &str) -> Vec<crate::hl7v2::known::open::Open> {
        let text = format!(
            "MSH|^~\\&|APP|NORTHLAB|EHR|SOUTHCLINIC|20260925090000||{event}|{control}|P|2.5.1\r{segments}\r"
        );
        let stamped = Stamped::now();
        let charset = ferrobridge_hl7v2::decode::Charset::Ascii;
        let received = receive(text.as_bytes(), charset, structure_for, stamped.stamp());
        let Received::Parsed(inbound) = received else {
            panic!("a message the parser takes");
        };
        let message = inbound.parsed().message();
        let asides = untold(message, &About::default(), &Arrived::default());
        listed(
            &asides,
            ("APP", "NORTHLAB"),
            (control, Some("composition-1")),
        )
    }

    #[test]
    fn the_queue_names_each_segment_once_and_no_value() {
        let segments = format!("{PATIENT}\rPV1|1|I\rAL1|1||^Synthetic one\rAL1|2||^Synthetic two");
        let open = queued("ADT^A01^ADT_A01", "M-1", &segments);
        let [one] = open.as_slice() else {
            panic!("one item for both allergies: {open:?}");
        };
        assert_eq!(
            (
                "not-in-record/APP^NORTHLAB/AL1/segment-not-in-record",
                "segment-not-in-record"
            ),
            (one.key.as_str(), one.code)
        );
        assert!(one.reason.starts_with("AL1: "), "{}", one.reason);
        assert!(!one.reason.contains("Synthetic"), "{}", one.reason);
    }

    #[test]
    fn each_death_the_record_lacks_is_an_item_of_its_own() {
        let dead = format!("{PATIENT}{}Y\rPV1|1|I", "|".repeat(25));
        let keys: BTreeSet<String> = ["M-1", "M-2", "M-1"]
            .into_iter()
            .flat_map(|control| queued("ADT^A08^ADT_A01", control, &dead))
            .map(|open| open.key)
            .collect();
        assert_eq!(
            2,
            keys.len(),
            "one item for each message, and a repeat is the same: {keys:?}"
        );
    }

    #[test]
    fn what_restricts_a_message_is_one_item_that_names_its_composition() {
        let segments = format!("{PATIENT}\rPD1{0}Y\rPV1|1|I\rARV|1|A|DEM", "|".repeat(12));
        let open = queued("ADT^A01^ADT_A01", "M-1", &segments);
        let [one] = open.as_slice() else {
            panic!("one item for both fields: {open:?}");
        };
        assert_eq!("restriction-not-kept", one.code);
        assert_eq!(Some("composition-1"), one.composition.as_deref());
        assert!(one.reason.starts_with("ARV-3, PD1-12: "), "{}", one.reason);
    }

    #[test]
    fn closing_one_field_leaves_another_open() {
        let segments =
            format!("{PATIENT}\rPD1|SYNTHETIC-DEPENDENCY|SYNTHETIC-ARRANGEMENT\rPV1|1|I");
        let keys: Vec<String> = queued("ADT^A01^ADT_A01", "M-1", &segments)
            .into_iter()
            .map(|open| open.key)
            .collect();
        assert_eq!(
            vec![
                "not-in-record/APP^NORTHLAB/PD1/field-not-in-record/PD1-1",
                "not-in-record/APP^NORTHLAB/PD1/field-not-in-record/PD1-2",
            ],
            keys
        );
    }
}
