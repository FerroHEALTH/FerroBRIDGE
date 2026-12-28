// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a message says that is not in the record, for its sender.
//!
//! An `AA` says that the message is taken (HL7 v2.5.1 §2.9.2.2), so what of it
//! no composition holds is named beside it as a warning. The compositions are
//! asked for what they hold, so a segment nobody thought of is named too. What
//! is not named, and why, is in the lists here and in the book. No specification
//! governs this: our own design.

pub(super) mod fields;
pub mod queue;

use std::collections::{BTreeMap, BTreeSet};

use ferrobridge_hl7v2::map::carried::Carried;
use ferrobridge_hl7v2::map::encapsulated::FILE_OF_RESULT;
use ferrobridge_hl7v2::parse::{Component, Field, Location, Message, Repetition, Segment};
use fhirconnect::engine::origin::OriginalContent;

use crate::facade::ingest::arrived::Arrived;
use crate::hl7v2::beside::{FORMALISM, written};
use crate::hl7v2::disposition::Disposition;
use crate::hl7v2::labels;
use crate::hl7v2::layout::Layout;
use crate::hl7v2::said;
use crate::hl7v2::status::Absence;
use crate::hl7v2::times;
use crate::hl7v2::untold::fields::{
    ADMINISTRATIVE, BILLING, CARE, ENVELOPE, IN_AN_SPM, OF_A_RESULT, OF_A_SOURCE, OF_AN_ALLERGY,
    ORDER, SOURCE, VISIT, is_ordinary, lists,
};
use crate::hl7v2::visit::read::is_read;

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
    /// The file of a result that is stored.
    File,
    /// The value of a result that is final and stored, which the sender leaves out.
    NoValue,
    /// The value of such a result, which has a comment.
    NoValueCommented,
    /// The value of such a result, which the sender deletes.
    ValueDeleted,
    /// The value of such a result, for which another device has one.
    NoValueOfDevice,
    /// A field without a place.
    Field,
    /// A type or a body site in the order that is another than its SPM names.
    OtherSpecimen,
    /// A code without a translation, for want of which something the message brings
    /// beside the rest is left out.
    Uncoded,
    /// A field of a visit that is stored.
    AsSent,
    /// A field of an allergy that is stored.
    OfAnAllergy,
    /// A discharge disposition without a death.
    Disposition,
    /// A discharge disposition that says that the patient died, without a death.
    DispositionOfDeath,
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
                "this test is not in the record: it has no value, or a status that is not stored, so nothing shows that it was asked for"
            }
            Self::Range => "the reference range of this result is not in the record",
            Self::File => {
                "this file is not in the record: the mapping of this source stores the result and not the file. Get the file from the sender. To store the next ones, let the mapping of your site read the extension `http://hl7.org/fhir/5.0/StructureDefinition/extension-Observation.value` of the Observation, as the shipped set `hl7v2-laboratory` does"
            }
            Self::NoValue => {
                "this result says that it is final and has no value (OBX-5 is empty). It is stored without one, and a unit alone is not stored: send it again as a correction (OBX-11 `C`) with its value, or with OBX-11 `X` when there is none"
            }
            Self::NoValueCommented => {
                "this result says that it is final, has no value (OBX-5 is empty) and has a comment (NTE). It is stored without a value and with its comment, and a unit alone is not stored: when it has a value, send it again as a correction (OBX-11 `C`) with it, and send a test that gave none with OBX-11 `X`"
            }
            Self::ValueDeleted => {
                "this result says that it is final and deletes its value (OBX-5 `\"\"`). It is stored without one, and a unit alone is not stored: when there is a value, send the result as a correction (OBX-11 `C`), or with OBX-11 `X` when there is none"
            }
            Self::NoValueOfDevice => {
                "this result says that it is final and has no value, and another device (OBX-18) has one for this test, which stands. This one is stored without a value: when its device has one, send it as a correction (OBX-11 `C`) that names this device in OBX-18, and send OBX-11 `X` with this device when it has none"
            }
            Self::Field => "these fields are not in the record as data",
            Self::OtherSpecimen => {
                "the order (OBR-15) names another specimen type or body site than its SPM segment does. The record has that of the SPM (SPM-4, SPM-8), and this one is not in it: look which of the two is right, and send the report again as a correction when it is this one"
            }
            Self::Uncoded => {
                "the terminology server has no translation for this code, and what it is the status of, such as the order of a result, is not in the record without it"
            }
            Self::AsSent => {
                "these fields are not in the record as data: the visit keeps its PV1 and PV2 as they were sent, where no query finds them"
            }
            Self::OfAnAllergy => {
                "these fields are not in the record as data: the allergy keeps its segment as it was sent, and its Comment quotes the severity and the clinical status"
            }
            Self::Disposition => {
                "the discharge disposition is not in the record as data. If it says that the patient died, the record does not show the death: state it in PID-29 and PID-30. The terminology server does not say what the code means: load a ConceptMap from http://terminology.hl7.org/CodeSystem/v2-0112 to http://terminology.hl7.org/CodeSystem/discharge-disposition"
            }
            Self::DispositionOfDeath => {
                "this code says that the patient died, and the record does not show the death: state it in PID-29 and PID-30"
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
            Self::File => Some("file-not-in-record"),
            Self::NoValue | Self::NoValueCommented | Self::NoValueOfDevice => {
                Some("result-without-value")
            }
            Self::ValueDeleted => Some("result-value-deleted"),
            Self::Field | Self::OtherSpecimen => Some("field-not-in-record"),
            Self::Uncoded => Some("status-not-translated"),
            Self::Disposition | Self::DispositionOfDeath => Some("disposition-not-in-record"),
            Self::Death | Self::DeathUnread | Self::DeathOfAccident => Some("death-not-in-record"),
            Self::AsSent | Self::OfAnAllergy => None,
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
    /// What the discharge disposition (PV1-36) says of a death.
    pub disposition: Disposition,
    /// The codes without a translation for want of which something is left out.
    pub uncoded: Vec<Location>,
    /// The segments the answer names already, each with its place among those of
    /// its id.
    pub told: BTreeSet<(String, usize)>,
    /// Each result that is final and holds no value, by its OBX from one, with why.
    pub valueless: BTreeMap<usize, Absence>,
    /// Each result without a value whose flag or range the answer names already, by its
    /// OBX from one.
    pub judged: BTreeSet<usize>,
}

impl About {
    /// Whether the time at `at` is stored: a composition holds it, or the visit or the
    /// patient index does.
    pub(in crate::hl7v2) fn stores(&self, at: &Location, arrived: &Arrived) -> bool {
        match (&*at.segment, at.field) {
            ("PV1", Some(44 | 45)) if self.visit == Visit::Written => true,
            ("PID", Some(29)) if self.is_death_told => true,
            (id, Some(field)) => (self.carried.iter())
                .filter(|one| (&*one.segment, one.sequence) == (id, at.sequence))
                .filter(|one| one.field == field)
                .any(|one| {
                    // The time of a measurement stands with its report, whatever wrote it there.
                    let is_read = times::is_timed(id, field) && arrived.holds(&one.full_url);
                    is_read || arrived.holds_element(&one.full_url, &one.path)
                }),
            (_, None) => false,
        }
    }
}

/// Places of the message that are not in the record, and why.
pub type Aside = (Vec<Location>, Why);

/// Returns PV1 and PV2 of `message` as they were sent, when one has a field the
/// composition of a visit has no place for, or `is_open` says so of a time in it.
#[must_use]
pub fn as_sent(message: &Message, is_open: bool) -> Option<OriginalContent> {
    let visit = || {
        let segments = message.segments().iter();
        segments.filter(|segment| VISIT.contains(&segment.id()))
    };
    let has_open = |segment: &Segment| {
        valued(segment).any(|field| !is_read(segment.id(), field) || is_repeated(segment, field))
    };
    (is_open || visit().any(has_open)).then(|| {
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

/// Returns the place, from 1, of each valued repetition of `field` of `segment` after its
/// first: the visit holds one value of each field it is made from.
fn further(segment: &Segment, field: usize) -> impl Iterator<Item = usize> {
    let repetitions = segment.field(field).map_or_default(Field::repetitions);
    (1_usize..)
        .zip(repetitions)
        .skip(1)
        .filter(|(_, one)| one.is_valued())
        .map(|(place, _)| place)
}

/// Whether `field` of `segment` has a valued repetition after its first.
fn is_repeated(segment: &Segment, field: usize) -> bool {
    further(segment, field).next().is_some()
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
    /// Why the segment, a result that is final, has no value.
    absence: Option<Absence>,
    /// The SPM segments of the segment, an order.
    specimens: Vec<&'a Segment>,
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

    /// Whether the segment is a result that is a file, which the record does not hold.
    fn has_file_left_out(&self) -> bool {
        let mut of_the_value = self.written().filter(|one| one.field == 5);
        self.segment.id() == "OBX"
            && self.segment.text(2) == Some("ED")
            && of_the_value
                .next()
                .is_some_and(|one| !self.arrived.holds_extension(&one.full_url, FILE_OF_RESULT))
    }

    /// Returns the parts of the specimen source of an order that the record does not
    /// hold.
    fn of_the_source(&self) -> Vec<(Why, Location)> {
        let source = (self.segment.field(SOURCE)).filter(|_| self.segment.id() == "OBR");
        let repetitions = source.map_or_default(Field::repetitions);
        let mut told = Vec::new();
        for (repetition, value) in (1_usize..).zip(repetitions) {
            for (component, element) in OF_A_SOURCE {
                let is_valued = value.component(component).is_some_and(Component::is_valued);
                let is_held = element.is_some_and(|path| {
                    (self.written().filter(|one| one.field == SOURCE))
                        .any(|one| self.arrived.holds_element(&one.full_url, path))
                });
                if !is_valued || is_held {
                    continue;
                }
                if let Some(why) = self.beside_the_specimens(value, component) {
                    let mut at = self.at(SOURCE);
                    at.repetition = Some(repetition);
                    at.component = Some(component);
                    told.push((why, at));
                }
            }
        }
        told
    }

    /// Returns why `component` of `source`, the specimen source of an order, is told when the
    /// record does not hold it, `None` when an SPM of the order says the same.
    // NOTE: HL7 v2.5.1 §7.4.1.15 keeps OBR-15 for older systems, and §7.4.3 has the SPM describe
    // the specimen: which of two that differ is stored is our own design.
    fn beside_the_specimens(&self, source: &Repetition, component: usize) -> Option<Why> {
        let field = IN_AN_SPM.iter().find(|(own, _)| *own == component);
        let Some(&(_, field)) = field else {
            return Some(Why::Field);
        };
        // The code and the name.
        let source = source.component(component);
        let own = [1, 2].map(|part| source.and_then(|source| source.subcomponent(part)));
        let own: Vec<&str> = own.into_iter().flatten().collect();
        let is_stated = |specimen: &&&Segment| {
            said::component(specimen, field, 1).is_some()
                || said::component(specimen, field, 2).is_some()
        };
        let mut stated = self.specimens.iter().filter(is_stated).peekable();
        if stated.peek().is_none() {
            return Some(Why::Field);
        }
        let is_same = stated.any(|specimen| {
            let theirs = [1, 2].map(|part| said::component(specimen, field, part));
            let mut theirs = theirs.into_iter().flatten();
            theirs.any(|theirs| own.iter().any(|own| own.eq_ignore_ascii_case(theirs)))
        });
        match component {
            _ if is_same => None,
            // The method is free text, so two ways to write it are not two methods.
            3 => Some(Why::Field),
            _ => Some(Why::OtherSpecimen),
        }
    }

    /// Returns what of an order, its result or its specimen changes how the result is
    /// read and is not in the record.
    fn of_a_result(&self) -> Vec<(Why, Location)> {
        let mut told = self.missing(&OF_A_RESULT, Why::Field);
        told.extend(self.of_the_source());
        told
    }

    /// Returns the fields of `list` that the record does not hold, each told as `why`.
    fn missing(&self, list: &[(&str, &[usize])], why: Why) -> Vec<(Why, Location)> {
        valued(self.segment)
            .filter(|field| lists(list, self.segment.id(), *field))
            .filter(|field| !is_ordinary(self.segment, *field) && !self.holds(*field))
            .map(|field| (why, self.at(field)))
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
        let further = valued(self.segment)
            .filter(|field| is_written && is_read(id, *field))
            .flat_map(|field| further(self.segment, field).map(move |place| (field, place)))
            .map(|(field, repetition)| {
                let mut at = self.at(field);
                at.repetition = Some(repetition);
                (Why::AsSent, at)
            });
        valued(self.segment)
            .filter(|field| !labels::is_about_access(id, *field))
            .filter(|field| {
                if is_written {
                    !is_read(id, *field) && !lists(&BILLING, id, *field)
                } else {
                    lists(&CARE, id, *field)
                }
            })
            .filter(|field| !is_ordinary(self.segment, *field) && !self.holds(*field))
            .map(|field| {
                let is_asked = (id, field) == ("PV1", 36) && !self.is_dead;
                let why = match self.about.disposition {
                    Disposition::Unknown if is_asked => Why::Disposition,
                    Disposition::Died if is_asked => Why::DispositionOfDeath,
                    _ if is_written => Why::AsSent,
                    _ => Why::Field,
                };
                (why, self.at(field))
            })
            .chain(further)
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
        told.extend(self.of_a_result());
        if let Some(absence) = self.absence {
            let why = match absence {
                Absence::LeftOut => Why::NoValue,
                Absence::Commented => Why::NoValueCommented,
                Absence::Deleted => Why::ValueDeleted,
                Absence::OfAnotherDevice => Why::NoValueOfDevice,
            };
            told.push((why, self.at(5)));
        }
        if self.has_file_left_out() {
            told.push((Why::File, self.at(5)));
        }
        told.extend(self.missing(&OF_AN_ALLERGY, Why::OfAnAllergy));
        let is_judged = self.about.judged.contains(&self.sequence);
        if id == "OBX" && !is_judged && self.segment.field(7).is_some_and(Field::is_valued) {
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
    let layout = Layout::of(message);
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
            absence: (about.valueless)
                .get(sequence)
                .copied()
                .filter(|_| id == "OBX"),
            specimens: if id == "OBR" {
                layout.specimens_of(message, index)
            } else {
                Vec::new()
            },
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
            asked.of_a_result()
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
    if !about.uncoded.is_empty() {
        asides.insert(Why::Uncoded, about.uncoded.clone());
    }
    asides.into_iter().map(|(why, at)| (at, why)).collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use ferrobridge_hl7v2::inbound::{Received, receive};
    use ferrobridge_hl7v2::parse::structure::structure_for;

    use super::{About, Arrived, Disposition, Visit, Why, untold};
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
    fn a_further_doctor_and_the_service_of_a_visit_are_told() {
        // PV1-9 is the consulting doctor and PV1-10 the hospital service.
        let segments =
            format!("{PATIENT}\rPV1|1|I|||||||DR-1^One~DR-2^Two~DR-3^Three|SYNTHETIC-SERVICE");
        let about = About {
            visit: Visit::Written,
            ..About::default()
        };
        assert_eq!(
            vec![(at(&["PV1^1^10", "PV1^1^9^2", "PV1^1^9^3"]), Why::AsSent)],
            told("ADT^A01^ADT_A01", &segments, &about)
        );
        assert_eq!(
            0,
            told("ADT^A01^ADT_A01", &segments, &About::default()).len()
        );
    }

    #[test]
    fn a_status_without_a_translation_is_told_at_its_field() {
        let order = ferrobridge_hl7v2::parse::Location::segment("ORC", 1).with_field(1);
        let about = About {
            uncoded: vec![order],
            ..About::default()
        };
        let segments = "PID|1||1^^^NORTHLAB^MR||Synthetic^Sam\rORC|NW|F-1\rOBR|1|F-1||P^Panel^L";
        assert!(
            told("ORU^R01^ORU_R01", segments, &about).contains(&(at(&["ORC^1^1"]), Why::Uncoded))
        );
        assert_eq!(Some("status-not-translated"), Why::Uncoded.code());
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
    fn a_disposition_is_asked_about_unless_it_is_no_death_or_the_death_is_told() {
        let of = |died: &str, disposition| {
            let segments = format!(
                "{PATIENT}{}{died}\rPV1|1|I{}SYNTHETIC-DISPOSITION",
                "|".repeat(25),
                "|".repeat(34)
            );
            let about = About {
                visit: Visit::Written,
                is_death_told: true,
                disposition,
                ..About::default()
            };
            told("ADT^A03^ADT_A03", &segments, &about)
        };
        let place = || at(&["PV1^1^36"]);
        for (asked, why) in [
            (Disposition::Unknown, Why::Disposition),
            (Disposition::Died, Why::DispositionOfDeath),
        ] {
            assert_eq!(vec![(place(), why)], of("", asked));
        }
        assert!(Why::Disposition.text().contains("load a ConceptMap"));
        let died = Why::DispositionOfDeath.text();
        assert!(died.starts_with("this code says that the patient died"));
        assert_eq!(
            vec![(place(), Why::AsSent)],
            of("", Disposition::Left),
            "the patient left another way"
        );
        assert_eq!(
            vec![(place(), Why::AsSent)],
            of("Y", Disposition::Died),
            "PID-30 tells the death"
        );
    }

    #[test]
    fn the_role_of_a_contact_is_told_unless_it_is_unknown() {
        // NK1-7 is the contact role: C is the emergency contact and U is unknown (table 0131).
        let contact = |role: &str| {
            format!("{PATIENT}\rNK1|1|Synthetic^Kim|SPO^Spouse^HL70063||||{role}\rPV1|1|I")
        };
        for (role, expected) in [
            (
                "C^Emergency Contact^HL70131",
                vec![(at(&["NK1^1^7"]), Why::Field)],
            ),
            ("U^Unknown^HL70131", Vec::new()),
            ("", Vec::new()),
        ] {
            let found = told("ADT^A08^ADT_A01", &contact(role), &About::default());
            assert_eq!(expected, found, "{role}");
        }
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

    /// Returns the fields told of `segment` beside a result and its order.
    fn read_with(segment: &str) -> Vec<String> {
        let segments =
            format!("PID|1||1^^^NORTHLAB^MR||Synthetic^Sam\rOBR|1||F-1|P^Panel^L\r{segment}");
        told(
            "ORU^R01^ORU_R01",
            &segments,
            &About {
                told: BTreeSet::from([(String::from("SPM"), 1), (String::from("OBX"), 1)]),
                ..About::default()
            },
        )
        .into_iter()
        .filter(|(_, why)| *why == Why::Field)
        .flat_map(|(places, _)| places)
        .collect()
    }

    /// Returns a segment `id` with `value` in `field` alone.
    fn with(id: &str, field: usize, value: &str) -> String {
        format!("{id}{}{value}", "|".repeat(field))
    }

    #[test]
    fn each_field_that_changes_how_a_result_is_read_is_told_with_a_value_alone() {
        let fields: [(&str, &[usize]); 2] = [
            (
                "SPM",
                &[5, 6, 9, 10, 12, 14, 16, 20, 21, 22, 23, 24, 27, 28],
            ),
            ("OBX", &[9, 10, 20, 22]),
        ];
        for (id, positions) in fields {
            for field in positions {
                let place = format!("{id}^1^{field}");
                let found = read_with(&with(id, *field, "SYNTHETIC"));
                assert_eq!(vec![place], found, "{id}-{field} with a value");
                for empty in ["", "\"\"", "^^"] {
                    let found = read_with(&with(id, *field, empty));
                    assert_eq!(0, found.len(), "{id}-{field} with {empty:?}: {found:?}");
                }
            }
        }
    }

    #[test]
    fn each_field_of_an_order_that_changes_how_its_result_is_read_is_told() {
        for field in [9, 12, 13, 31, 39, 45, 46, 47] {
            let order = with("OBR", field, "SYNTHETIC");
            let found = told(
                "ORU^R01^ORU_R01",
                &format!(
                    "PID|1||1^^^NORTHLAB^MR||Synthetic^Sam\r{order}\rOBX|1|NM|T^Test^L||5.4||||||F"
                ),
                &About::default(),
            );
            let place = format!("OBR^1^{field}");
            assert!(
                found.contains(&(vec![place], Why::Field)),
                "OBR-{field}: {found:?}"
            );
        }
    }

    #[test]
    fn a_value_that_repeats_is_told_once() {
        assert_eq!(at(&["SPM^1^9"]), read_with(&with("SPM", 9, "LEFT~UPPER")));
    }

    #[test]
    fn an_ordinary_code_is_not_told() {
        for (id, field, value) in [
            ("SPM", 6, "NONE"),
            ("SPM", 20, "Y"),
            ("SPM", 22, "G^Good^HL70491"),
            ("SPM", 22, "E"),
            ("SPM", 23, "A~P^Preferred^HL70492"),
            ("OBX", 10, "N"),
            ("OBX", 22, "EVN"),
        ] {
            let found = read_with(&with(id, field, value));
            assert_eq!(0, found.len(), "{id}-{field} with {value}: {found:?}");
        }
        // The same letter of a list of the laboratory's own can say anything.
        for (field, value) in [
            (22, "G^Synthetic grade^L"),
            (22, "P"),
            (23, "A~I"),
            (6, "NONE~EDTK"),
        ] {
            let found = read_with(&with("SPM", field, value));
            assert_eq!(vec![format!("SPM^1^{field}")], found, "{value}");
        }
    }

    #[test]
    fn the_modifiers_of_the_specimen_source_of_an_order_are_told() {
        // OBR-15.1 is the specimen, .4 its body site and .5 the modifier of that site.
        let order = with("OBR", 15, "SYNTHETIC&&L^ADDITIVE^^FOOT^LEFT^TOURNIQUET^P");
        let segments = format!(
            "PID|1||1^^^NORTHLAB^MR||Synthetic^Sam\r{order}\rOBX|1|NM|T^Test^L||5.4||||||F"
        );
        let found = told("ORU^R01^ORU_R01", &segments, &About::default());
        let places = at(&[
            "OBR^1^15^1^1",
            "OBR^1^15^1^2",
            "OBR^1^15^1^4",
            "OBR^1^15^1^5",
            "OBR^1^15^1^6",
        ]);
        assert!(found.contains(&(places, Why::Field)), "{found:?}");

        // Nothing is said of a component that is empty, or of the role (OBR-15.7).
        let plain = segments.replace("^ADDITIVE^^FOOT^LEFT^TOURNIQUET^P", "^^VENOUS^^^^P");
        let found = told("ORU^R01^ORU_R01", &plain, &About::default());
        let places = at(&["OBR^1^15^1^1", "OBR^1^15^1^3"]);
        assert!(found.contains(&(places, Why::Field)), "{found:?}");
    }

    /// Returns what is told of the specimen source `source` of an order beside `specimen`.
    fn beside(source: &str, specimen: &str) -> Vec<(Vec<String>, Why)> {
        let order = with("OBR", 15, source);
        let segments = format!(
            "PID|1||1^^^NORTHLAB^MR||Synthetic^Sam\r{order}\rOBX|1|NM|T^Test^L||5.4||||||F\r{specimen}"
        );
        let mut found = told("ORU^R01^ORU_R01", &segments, &About::default());
        found.retain(|(places, _)| places.iter().any(|at| at.starts_with("OBR^1^15")));
        found
    }

    #[test]
    fn a_specimen_source_that_differs_from_the_specimen_is_told() {
        let of = |place: &str, why| vec![(at(&[place]), why)];
        let blood = "SPM|1|||BLD^Whole blood^HL70487|||VENOUS|ARM^Left arm";
        let (kind, site) = ("OBR^1^15^1^1", "OBR^1^15^1^4");
        for (source, expected) in [
            ("UR&Urine", of(kind, Why::OtherSpecimen)),
            ("^^^LEG&Left leg", of(site, Why::OtherSpecimen)),
            ("^^By hand", of("OBR^1^15^1^3", Why::Field)),
            ("BLD", Vec::new()),
            ("B&whole blood&L^^VENOUS^ARM", Vec::new()),
        ] {
            assert_eq!(expected, beside(source, blood), "{source}");
        }
        // The SPM names no type, so nothing contradicts that of the order, which is lost.
        assert_eq!(of(kind, Why::Field), beside("UR", "SPM|1|SPC-1"));
        // The specimen of the next order says nothing of this one.
        let next = "OBR|2\rOBX|1|NM|T^Test^L||5.4||||||F\rSPM|1|||UR";
        assert_eq!(of(kind, Why::Field), beside("BLD", next));
    }
}
