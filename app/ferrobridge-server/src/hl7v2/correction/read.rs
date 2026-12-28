// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What each OBR of a message says of its results, and the number that names
//! them.
//!
//! The OBX segments after an OBR are its results (HL7 v2.5.1 §7.3.1), and the
//! ones with one observation identifier and sub-ID are one result, which "is
//! replaced or deleted as a unit" (§7.4.2.11). The same test measured at another
//! time (OBX-14) is another result. In a report by specimen the OBX segments
//! between a specimen and its first OBR are of the specimen, and of no order.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::{Field, Location, Message, Segment};
use jiff::Timestamp;

use super::kin::{self, Kin};
use super::plan::Said;
use super::plan::status::Status;
use super::quantity::{
    OF_THE_VALUE, both, fills, joined, number_of, quantity_of, value_of, value_with_system,
};
use crate::hl7v2::absent;
use crate::hl7v2::blocks::Blocks;
use crate::hl7v2::layout::Layout;
use crate::hl7v2::measured::{Stated, ordered, stated, unstored};
use crate::hl7v2::origin;
use crate::hl7v2::pending;
use crate::hl7v2::said::{component, digest, named, number};
use crate::hl7v2::status::NULL;
use crate::hl7v2::times;
use crate::hl7v2::units::{self, Given};
use crate::identity::placed::{Digest, Issuer};
use crate::identity::result::{Apart, Mark, Measured, Report, Stored};
use crate::identity::store::Store;

/// What the digest of an ordered test is taken for.
const TEST: &str = "placed.result.test";

/// What the digest of a test and its sub-ID is taken for.
pub(super) const WHAT: &str = "placed.result.what";

/// What the digest of the device that measured a result is taken for.
const DEVICE: &str = "placed.result.device";

/// What the digest of a test and its device is taken for, when two devices measured it.
const APART: &str = "placed.result.apart";

/// What the digest of all a message says of a result is taken for.
const CONTENT: &str = "placed.result.content";

/// What the digest of a time is taken for.
const TIME: &str = "placed.result.time";

/// The fields of an OBX that say nothing of the result: the counter (OBX-1),
/// and the status (OBX-11) and the time (OBX-14), which are read on their own.
const BESIDE: [usize; 3] = [1, 11, 14];

/// The fields of an OBX a reader judges the value by: the reference range
/// (OBX-7), the flags (OBX-8) and the method (OBX-17).
const READ: [usize; 3] = [7, 8, 17];

/// Those of them that say nothing without a value.
const OF_A_VALUE: [usize; 2] = [7, 8];

/// One result of an order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unit {
    /// The place of each of its OBX segments among those of the message, from
    /// one.
    pub segments: Vec<usize>,
    /// When it was measured, `None` when nobody states it.
    pub measured: Option<Measured>,
    /// The first moment that measurement can have ended.
    pub ended: Option<Timestamp>,
    /// The code of the test (OBX-3), or its name without one.
    pub code: String,
    /// The digest of its text and what the failures queue knows that by, when it is
    /// pending with one.
    pub pending: Option<(Digest, String)>,
    /// Whether the message takes it back (OBX-11 `D`, `W`).
    pub withdraws: bool,
    /// Whether it names its own time (OBX-14).
    pub timed: bool,
    /// Whether a comment (NTE) or the words of a test that gives none stand beside it.
    pub noted: bool,
    /// How its value is written.
    pub written: Written,
    /// What it says of the others it belongs to.
    pub kin: Kin,
    /// What it says.
    pub said: Said,
}

/// How the value of a result is written, for one that is taken back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Written {
    /// Words without a digit, such as `withdrawn`, where a number may stand.
    Words,
    /// A number without its unit (OBX-6).
    Bare,
    /// Anything else, or nothing.
    Whole,
}

impl Unit {
    /// Whether the value it names is the one of `stored`, or none.
    ///
    /// Words where a number stands name no value. A number is the same one with its unit in one
    /// of the two alone.
    // NOTE: no specification governs this: our own design; HL7 table 0085 says nothing of what a
    // result that is taken back holds in OBX-5.
    pub(super) fn names(&self, stored: &Stored) -> bool {
        self.said.value.is_none()
            || self.said.wording().is_one_value(stored.wording())
            || (self.written == Written::Words && stored.number.is_some())
    }

    /// Whether it names a value, and that can be the one of `stored`: the same, or
    /// the same number.
    pub(super) fn can_name(&self, stored: &Stored) -> bool {
        let is_same = self.said.wording().is_same_value(stored.wording());
        (self.said.value.is_some() && is_same)
            || is_one(self.said.number.as_ref(), stored.number.as_ref())
    }
}

/// Whether both digests are there and the same.
fn is_one(one: Option<&Digest>, other: Option<&Digest>) -> bool {
    one.is_some() && one == other
}

/// One OBR of a message with its results.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order<'a> {
    /// Its place among the OBR segments of the message, from one.
    pub sequence: usize,
    /// The filler order number (OBR-3, or ORC-3 without one) with who gave it.
    pub number: Option<(Issuer<'a>, &'a str)>,
    /// The test that was ordered (OBR-4).
    pub test: Digest,
    /// When its specimen was taken (OBR-7), `None` when nobody states it.
    pub ordered: Option<Measured>,
    /// What its report is known by when it is about a parent result (OBR-26).
    pub child: Option<Child>,
    /// Its results, in message order.
    pub units: Vec<Unit>,
    /// The results the message takes back (OBX-11 `D`, `W`).
    pub withdrawn: Vec<Unit>,
    /// The place of each OBX that takes back a result the same message brings anew,
    /// which corrects it then.
    pub replaced: Vec<usize>,
}

/// An order about a parent result: the antibiotics of one organism of a culture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Child {
    /// The test that was ordered (OBR-4) with the parent result it names.
    pub test: Digest,
    /// Whether it answers an antibiotic.
    pub is_antibiogram: bool,
}

/// Returns the parent result `order` names with the test that was ordered, `None` for none.
///
/// The words with it (OBR-26.3) are left out: the name of an organism changes.
// NOTE: HL7 v2.5.1 §7.4.1.26: OBR-26 and OBR-29 together identify the parent result, so two
// orders under one filler number that name two of them are two orders.
fn of_a_parent(store: &dyn Store, order: &Segment) -> Option<Digest> {
    let [test, sub] = [1, 2].map(|part| component(order, 26, part).unwrap_or_default());
    let is_named = !(test.is_empty() && sub.is_empty());
    let ordered = identifier(order, 4);
    is_named.then(|| digest(store, TEST, [&ordered, test, sub, written(order, 29)]))
}

impl Order<'_> {
    /// Returns what the report of the order is known by among `reports`, those of its number.
    ///
    /// One with antibiotics is known by its parent result as well, so that two orders under
    /// one number stay apart. An earlier release stored it without that: a report that holds
    /// each of its results is that one.
    pub(super) fn test_in(&self, reports: &[Report]) -> Digest {
        let Some(child) = &self.child else {
            return self.test.clone();
        };
        let mut known = reports.iter();
        if known.any(|report| report.test == child.test) {
            return child.test.clone();
        }
        let mut units = self.units.iter().chain(&self.withdrawn);
        let is_stored = units.all(|unit| {
            let mut own = reports.iter().filter(|report| report.test == self.test);
            own.any(|report| {
                let mut results = report.results.iter();
                results.any(|stored| stored.test() == unit.said.test())
            })
        });
        if child.is_antibiogram && !is_stored {
            child.test.clone()
        } else {
            self.test.clone()
        }
    }
}

/// Returns each OBR of `message` that has a result, in message order.
///
/// `sender` is the sending application and facility, as the message's route
/// names them, `store` takes the digests, and the times are read in `zones`.
#[must_use]
pub fn orders<'a>(
    message: &'a Message,
    sender: (&'a str, &'a str),
    store: &dyn Store,
    zones: &Zones<'_>,
) -> Vec<Order<'a>> {
    let at = message
        .header()
        .and_then(|header| header.text(7))
        .and_then(|made| times::instant(made, zones));
    let control_id = message.control_id().unwrap_or_default();
    let segments = message.segments();
    let mut orders: Vec<Order<'a>> = Vec::new();
    let mut control: Option<&'a Segment> = None;
    let measured = stated(message, zones);
    let devices: Vec<String> = lines(message, zones)
        .into_iter()
        .map(|line| line.device)
        .collect();
    let words = absent::words(message, zones);
    let layout = Layout::of(message);
    let children = Blocks::of(message).children;
    let (mut requests, mut results) = (0_usize, 0_usize);
    let mut open = false;
    for (index, segment) in segments.iter().enumerate() {
        match segment.id() {
            "ORC" if layout.control_follows => {
                if let Some(order) = orders.last_mut().filter(|_| open) {
                    order.number = order.number.or_else(|| number(segment, 3, sender));
                }
            }
            "SPM" if layout.specimen_leads => open = false,
            "ORC" => {
                control = Some(segment);
                open = false;
            }
            "OBR" => {
                requests = requests.saturating_add(1);
                open = true;
                let number = number(segment, 3, sender)
                    .or_else(|| control.take().and_then(|order| number(order, 3, sender)));
                orders.push(Order {
                    sequence: requests,
                    number,
                    test: digest(store, TEST, [identifier(segment, 4)]),
                    ordered: ordered(segment, zones).map(|time| measured_at(store, &time)),
                    child: of_a_parent(store, segment).map(|test| Child {
                        test,
                        is_antibiogram: children.contains(&requests),
                    }),
                    units: Vec::new(),
                    withdrawn: Vec::new(),
                    replaced: Vec::new(),
                });
            }
            // NOTE: HL7 v2.5.1 §9.5.2 has the parts of a document after its header, and they are no
            // results of the order the document is about.
            "TXA" => open = false,
            "OBX" => {
                results = results.saturating_add(1);
                let Some(order) = orders.last_mut().filter(|_| open) else {
                    continue;
                };
                let comments = segments
                    .iter()
                    .skip(index.saturating_add(1))
                    .take_while(|next| next.id() == "NTE");
                let time = results
                    .checked_sub(1)
                    .and_then(|place| measured.get(place)?.as_ref());
                let device = results.checked_sub(1).and_then(|place| devices.get(place));
                let has_words = words.contains_key(&results);
                let line = Read {
                    segment,
                    value: if has_words {
                        Cow::Borrowed(written(segment, 5))
                    } else {
                        value_with_system(segment, message.delimiters())
                    },
                    device: device.map_or("", String::as_str),
                    has_words,
                };
                let of_message = (at, control_id);
                add(order, store, (&line, comments), (results, time, of_message));
            }
            _ => {}
        }
    }
    let own_times = unstored(message, zones);
    relate(&mut orders, &kin::each(message, store), (store, &own_times));
    // The text of a pending result is no value of it.
    let texts = pending::texts(message, zones);
    for unit in orders.iter_mut().flat_map(|order| &mut order.units) {
        if let Some(first) = unit.segments.iter().find(|place| texts.contains(place)) {
            let text = unit.said.value.take();
            unit.said.values.clear();
            unit.said.quantities = None;
            unit.pending = text.map(|text| (text, pending::key(sender, control_id, *first)));
        }
    }
    for order in &mut orders {
        apart(order);
        by_device(order, store, control_id);
    }
    orders.retain(|order| {
        !(order.units.is_empty() && order.withdrawn.is_empty() && order.replaced.is_empty())
    });
    orders
}

/// Has each result of `orders` say what `each` OBX says of the others it belongs to, and which
/// of `own_times` it has, those that are not stored, whose digests `store` takes.
fn relate(
    orders: &mut [Order<'_>],
    each: &[Kin],
    (store, own_times): (&dyn Store, &BTreeMap<usize, Stated>),
) {
    for order in orders {
        for unit in &mut order.units {
            let places = unit.segments.iter();
            let lines: Vec<&Kin> = places
                .filter_map(|place| each.get(place.checked_sub(1)?))
                .collect();
            if let Some(first) = lines.first() {
                unit.kin = Kin {
                    is_one_line: lines.iter().all(|line| line.is_one_line),
                    ..(*first).clone()
                };
            }
            let own = (unit.segments.first()).and_then(|place| own_times.get(place));
            unit.kin.own_time = own.map(|time| measured_at(store, time));
            unit.kin.ordered.clone_from(&order.ordered);
            if let Some(block) = &mut unit.kin.block {
                block.ordered.clone_from(&order.ordered);
            }
        }
    }
}

/// An OBX as [`add`] takes it.
struct Read<'m> {
    /// The segment.
    segment: &'m Segment,
    /// Its value (OBX-5) as [`value_with_system`] has it.
    value: Cow<'m, str>,
    /// The device that measured it ([`Line::device`]).
    device: &'m str,
    /// Whether its value is the words of a test that gives none ([`absent::words`]).
    has_words: bool,
}

impl Read<'_> {
    /// Whether the field at `position` says something of the result.
    fn says(&self, position: usize) -> bool {
        let is_void = absent::is_bare(self.segment) && OF_A_VALUE.contains(&position);
        let is_no_unit = position == 6
            && units::is_measured(self.segment)
            && units::given(self.segment) == Given::No;
        !BESIDE.contains(&position) && !is_void && !is_no_unit
    }

    /// Whether a reader judges the result by the field at `position`. The words of a test
    /// that gives none are a comment of it.
    fn is_judged_by(&self, position: usize) -> bool {
        (READ.contains(&position) && self.says(position)) || (self.has_words && position == 5)
    }
}

/// Adds the result `line` with its `comments` to `order`: a unit of its own, or a further
/// part of the unit of the same test, sub-ID, time and device.
fn add<'a>(
    order: &mut Order<'_>,
    store: &dyn Store,
    (line, comments): (&Read<'a>, impl Iterator<Item = &'a Segment>),
    (sequence, time, (at, control_id)): (usize, Option<&Stated>, (Option<Timestamp>, &str)),
) {
    let segment = line.segment;
    let measured = time.map(|time| measured_at(store, time));
    let what = digest(store, WHAT, test_of(segment));
    let valued = segment.field(5).is_some_and(Field::is_valued) && !line.has_words;
    let value = valued.then(|| value_of(store, segment, &line.value));
    let (number, how) = number_of(store, segment);
    let number = number.filter(|_| valued);
    let fills = (value.as_ref()).map_or_else(Vec::new, |_| fills(store, segment));
    let clears = written(segment, 5) == NULL;
    let comments: Vec<String> = comments
        .flat_map(|comment| named(comment).filter(|(position, _)| *position != 1))
        .map(|(_, text)| text)
        .collect();
    let taken = |part: usize, wanted: &dyn Fn(usize) -> bool| -> BTreeSet<Digest> {
        named(segment)
            .filter(|(position, _)| wanted(*position))
            .map(|(position, text)| match position {
                5 => format!("OBX-5={}", line.value),
                _ => text,
            })
            .chain(comments.iter().cloned())
            .map(|text| digest(store, CONTENT, [part.to_string(), text]))
            .collect()
    };
    let content = |part| taken(part, &|position| line.says(position));
    let read = |part| taken(part, &|position| line.is_judged_by(position));
    let quantities = |part: usize| {
        let parts = named(segment).filter(|(position, _)| OF_THE_VALUE.contains(position));
        let parts = parts.map(|(_, text)| digest(store, CONTENT, [part.to_string(), text]));
        quantity_of(store, segment, (value.as_ref()?, parts.collect()))
    };
    let noted = line.has_words || !comments.is_empty();
    let device = (!line.device.is_empty()).then(|| digest(store, DEVICE, [line.device]));
    let status = Status::of(segment.text(11));
    let withdraws = withdraws(segment);
    let same = |unit: &&mut Unit| {
        unit.said.what == what
            && unit.measured == measured
            && unit.withdraws == withdraws
            && unit.said.mark.device == device
    };
    let verified = verified(status, value.as_ref(), (sequence, control_id));
    let Some(unit) = order.units.iter_mut().find(same) else {
        order.units.push(Unit {
            segments: vec![sequence],
            measured,
            ended: time.and_then(|time| time.ended),
            code: code(segment).to_owned(),
            pending: None,
            withdraws,
            timed: segment.field(14).is_some_and(Field::is_valued),
            noted,
            written: how,
            kin: Kin::default(),
            said: Said {
                status,
                what,
                apart: None,
                values: value.iter().cloned().collect(),
                quantities: quantities(0),
                verified,
                value,
                number,
                is_bare: how == Written::Bare,
                fills,
                clears,
                content: content(0),
                mark: Mark {
                    device,
                    read: read(0),
                },
                at,
            },
        });
        return;
    };
    let part = unit.segments.len();
    unit.segments.push(sequence);
    unit.said.content.extend(content(part));
    unit.said.mark.read.extend(read(part));
    unit.noted |= noted;
    unit.said.values.extend(value.clone());
    unit.said.verified.extend(verified);
    let stands = (unit.said.value.as_ref(), unit.said.quantities.take());
    unit.said.quantities = joined(store, stands, (value.as_ref(), quantities(part)));
    unit.said.value = both(store, unit.said.value.take(), value);
    // A value in parts is no number.
    unit.said.number = None;
    unit.said.fills.clear();
    if unit.written != how {
        unit.written = Written::Whole;
    }
    unit.said.clears |= clears;
    // One part that corrects makes the unit a correction, and one that is open keeps it open.
    unit.said.status = unit.said.status.with(status);
}

/// Returns the `value` of the OBX at `sequence` of the message `control_id` with where it came,
/// when `status` says that it is verified.
fn verified(
    status: Status,
    value: Option<&Digest>,
    (sequence, control_id): (usize, &str),
) -> BTreeMap<Digest, String> {
    let at = Location::segment("OBX", sequence).with_field(5);
    let value = value.filter(|_| status.is_verified()).into_iter();
    value
        .map(|value| (value.clone(), format!("{at} of the message {control_id}")))
        .collect()
}

/// Returns what names the test of `result` in its order: the test (OBX-3) and the
/// sub-ID (OBX-4).
fn test_of(result: &Segment) -> [String; 2] {
    [identifier(result, 3), written(result, 4).to_owned()]
}

/// One OBX of a message.
pub(in crate::hl7v2) struct Line<'m> {
    /// Its place among the segments of the message, from zero.
    pub(in crate::hl7v2) index: usize,
    /// Its place among the OBX segments, from one.
    pub(in crate::hl7v2) sequence: usize,
    /// The segment.
    pub(in crate::hl7v2) segment: &'m Segment,
    /// The result it is a line of, the same for each line of one.
    pub(in crate::hl7v2) of: Of,
    /// The device that measured it (OBX-18), empty when no line of the result names one.
    /// A line that names none is of the device of the line of its result before it, or
    /// after it when none is before.
    // NOTE: no specification governs this: our own design; a laboratory can name the device
    // on the first line of a result alone.
    pub(in crate::hl7v2) device: String,
}

/// What tells one result of a message from its others.
///
/// It is its order, its test and sub-ID, when it was measured, and whether it is taken
/// back.
pub(in crate::hl7v2) type Of = (usize, [String; 2], Option<[Vec<String>; 2]>, bool);

impl Line<'_> {
    /// Gives a line that names no device the last one of its result among `known`, and notes
    /// there the one it has.
    fn measure(&mut self, known: &mut BTreeMap<Of, String>) {
        if !self.device.is_empty() {
            known.insert(self.of.clone(), self.device.clone());
        } else if let Some(device) = known.get(&self.of) {
            self.device.clone_from(device);
        }
    }

    /// Whether `other` is a line of the same result: the device tells two results of one
    /// test apart.
    pub(in crate::hl7v2) fn is_of_one_result(&self, other: &Self) -> bool {
        self.of == other.of && self.device == other.device
    }

    /// Whether `other` tells of the same result, for a line without a value: no other device
    /// measured it, and when one of the two has only the name of the test, the other has it
    /// beside its code.
    pub(in crate::hl7v2) fn is_beside(&self, other: &Self) -> bool {
        self.is_of_one_test(other)
            && (self.device.is_empty() || other.device.is_empty() || self.device == other.device)
    }

    /// Whether `other` tells of the same test, at the same time, by another device.
    pub(in crate::hl7v2) fn is_of_another_device(&self, other: &Self) -> bool {
        self.is_of_one_test(other) && !self.is_beside(other)
    }

    /// Whether `other` tells of the same test at the same time, whichever device measured
    /// it. When one of the two has only the name of the test, the other has it beside its
    /// code.
    // NOTE: no specification governs this: our own design; a name is no identity of a test, so
    // nothing but what the sender is told of an empty line hangs on it.
    fn is_of_one_test(&self, other: &Self) -> bool {
        let (order, [test, sub], time, withdraws) = &self.of;
        let (its_order, [its_test, its_sub], its_time, its_withdraws) = &other.of;
        let is_named = |test: &str, segment: &Segment| {
            let name = test.strip_prefix(NAMED).filter(|name| !name.is_empty());
            name.is_some()
                && [2, 5]
                    .iter()
                    .any(|part| component(segment, 3, *part) == name)
        };
        (order, sub, time, withdraws) == (its_order, its_sub, its_time, its_withdraws)
            && (test == its_test
                || is_named(test, other.segment)
                || is_named(its_test, self.segment))
    }
}

/// Returns each OBX of `message` with the result it is a line of, its times read in
/// `zones`.
///
/// The OBX of one order with one test, sub-ID and time are one result (HL7 v2.5.1
/// §7.4.2.11), as [`orders`] finds them, and one that takes a value back is apart.
pub(in crate::hl7v2) fn lines<'m>(message: &'m Message, zones: &Zones<'_>) -> Vec<Line<'m>> {
    let layout = Layout::of(message);
    let mut measured = stated(message, zones).into_iter();
    let (mut order, mut sequence) = (0_usize, 0_usize);
    let mut lines = Vec::new();
    for (index, segment) in message.segments().iter().enumerate() {
        if layout.opens(segment) {
            order = order.saturating_add(1);
        }
        if segment.id() != "OBX" {
            continue;
        }
        sequence = sequence.saturating_add(1);
        let time = measured.next().flatten().map(|time| [time.from, time.to]);
        lines.push(Line {
            index,
            sequence,
            segment,
            of: (order, test_of(segment), time, withdraws(segment)),
            device: written(segment, 18).to_owned(),
        });
    }
    let mut before = BTreeMap::new();
    for line in &mut lines {
        line.measure(&mut before);
    }
    let mut after = BTreeMap::new();
    for line in lines.iter_mut().rev() {
        line.measure(&mut after);
    }
    lines
}

/// Whether `result` takes back one sent before (OBX-11 `D`, `W`).
fn withdraws(result: &Segment) -> bool {
    let status = result.text(11);
    status.is_some_and(|status| origin::WITHDRAWN.contains(&status))
}

/// Sets the results `order` takes back apart from those it brings.
///
/// One that comes with its replacement, final in full or in a part and with a value, is
/// corrected by it.
// NOTE: HL7 v2.5.1 §7.4.2.11: "a replacement (corrected) result may be transmitted later", and no
// text says what one in the same message is: our own design.
fn apart(order: &mut Order<'_>) {
    let (withdrawn, mut units): (Vec<Unit>, Vec<Unit>) = std::mem::take(&mut order.units)
        .into_iter()
        .partition(|unit| unit.withdraws);
    for unit in withdrawn {
        let mut fitting = units.iter_mut().filter(|one| {
            one.said.what == unit.said.what
                && !unit.said.mark.is_of_another_device(&one.said.mark)
                && one.measured == unit.measured
                && one.said.value.is_some()
                && matches!(
                    one.said.status,
                    Status::Final | Status::FinalOpen | Status::Corrects | Status::CorrectsOpen
                )
        });
        // Of two that fit, nothing says which one it was.
        if let (Some(anew), None) = (fitting.next(), fitting.next()) {
            anew.said.status = anew.said.status.with(Status::Corrects);
            order.replaced.extend(unit.segments);
        } else {
            order.withdrawn.push(unit);
        }
    }
    order.units = units;
}

/// Sets the results of `order` apart that two devices measured of one test at one time, in
/// the message `control` (MSH-10).
// NOTE: HL7 v2.5.1 §7.4.2.18: OBX-18 is the equipment instance that produced the observation; no
// text says what two of them for one test are: our own design.
fn by_device(order: &mut Order<'_>, store: &dyn Store, control: &str) {
    let tests: Vec<(Digest, Option<Measured>)> = (order.units.iter())
        .map(|unit| (unit.said.what.clone(), unit.measured.clone()))
        .collect();
    for unit in &mut order.units {
        let is_one = |(what, time): &&(Digest, Option<Measured>)| {
            *what == unit.said.what && *time == unit.measured
        };
        if tests.iter().filter(is_one).nth(1).is_none() {
            continue;
        }
        let Some(device) = unit.said.mark.device.as_ref() else {
            continue;
        };
        let test = unit.said.what.clone();
        let sequence = unit.segments.first().copied().unwrap_or(1);
        let at = Location::segment("OBX", sequence).with_field(18);
        unit.said.what = digest(store, APART, [test.to_string(), device.to_string()]);
        unit.said.apart = Some(Apart {
            test,
            named: format!("{at} of the message {control}"),
        });
    }
}

/// Returns the digests of `time`.
fn measured_at(store: &dyn Store, time: &Stated) -> Measured {
    let digests = |levels: &[String]| {
        levels
            .iter()
            .map(|level| digest(store, TIME, [level]))
            .collect()
    };
    Measured {
        from: digests(&time.from),
        to: digests(&time.to),
    }
}

/// Returns what the message wrote in the field of `segment` at `position`.
pub(in crate::hl7v2) fn written(segment: &Segment, position: usize) -> &str {
    segment.field(position).map_or("", Field::written)
}

/// Returns what tells the test in the `field` of `segment` (OBR-4, OBX-3) from
/// another: its code with the code's system, or its name without a code. A field with
/// the alternate code or name alone is known by that.
// NOTE: HL7 v2.5.1 chapter 2A, `CWE`: components 4 to 6 are the alternate identifier, its text
// and its coding system. §2.A.1.6: a coding system that is absent "will be taken to mean the
// locally-defined system", which HL7 table 0396 names `L`.
pub(in crate::hl7v2) fn identifier(segment: &Segment, field: usize) -> String {
    let part = |position| component(segment, field, position).unwrap_or_default();
    let is_alternate = part(1).is_empty() && part(2).is_empty();
    let [code, name, system] = if is_alternate { [4, 5, 6] } else { [1, 2, 3] }.map(part);
    match code {
        "" => format!("{NAMED}{name}"),
        code => {
            let system = if system.is_empty() { LOCAL } else { system };
            format!("code:{}:{code}{system}", code.len())
        }
    }
}

/// The coding system of a sender's own codes (HL7 table 0396).
pub(super) const LOCAL: &str = "L";

/// What opens the identifier of a test that has a name and no code.
const NAMED: &str = "name:";

/// The status that says that an earlier result changes, and that is all.
// NOTE: HL7 table 0085, `U`: "Results status change to final without retransmitting results
// already sent as 'preliminary'."
pub(super) const STATUS_ALONE: &str = "U";

/// Returns the code of the test of each OBX of `message`, in message order.
pub(in crate::hl7v2) fn codes(message: &Message) -> Vec<&str> {
    message
        .segments()
        .iter()
        .filter(|segment| segment.id() == "OBX")
        .map(code)
        .collect()
}

/// Returns of each OBX of `message`, in message order, whether it takes a result
/// back and does not say its value.
pub(super) fn withdrawn_without_value(message: &Message) -> Vec<bool> {
    let results = message.segments().iter();
    results
        .filter(|segment| segment.id() == "OBX")
        .map(|result| {
            let status = result.text(11).unwrap_or_default();
            origin::WITHDRAWN.contains(&status) && !result.field(5).is_some_and(Field::is_valued)
        })
        .collect()
}

/// Returns the code of the test of `result`, or its name without one, and the alternate
/// ones when it has neither.
fn code(result: &Segment) -> &str {
    [1, 2, 4, 5]
        .into_iter()
        .find_map(|position| component(result, 3, position))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::map::zone::Zones;
    use ferrobridge_hl7v2::parse::lex::lex;

    use super::{codes, lines, orders};
    use crate::identity::store::MemoryStore;

    /// The number of each order of a message of `kind`, with its OBX segments.
    fn read(kind: &str, segments: &[&str]) -> Vec<(Option<String>, Vec<usize>)> {
        let head = format!("MSH|^~\\&|LAB|NORTHLAB|||20260925150000+0000||{kind}|1|P|2.5.1");
        let text = [&[head.as_str()], segments].concat().join("\r") + "\r";
        let message = lex(&text, Charset::Ascii)
            .expect("the message lexes")
            .message;
        let store = MemoryStore::default();
        let zones = Zones::of(&message, None);
        orders(&message, ("LAB", "NORTHLAB"), &store, &zones)
            .iter()
            .map(|order| {
                let number = order.number.map(|(_, number)| number.to_owned());
                let places = order.units.iter().flat_map(|unit| unit.segments.clone());
                (number, places.collect())
            })
            .collect()
    }

    #[test]
    fn a_result_is_known_by_its_alternate_code_when_that_is_the_only_one() {
        for (tests, is_one, code) in [
            (
                ["^^^2823-3^Potassium^LN", "^^^2951-2^Sodium^LN"],
                false,
                "2951-2",
            ),
            (
                ["^^^2823-3^Potassium^LN", "^^^2823-3^Kalium^LN"],
                true,
                "2823-3",
            ),
            (["^^^^Potassium", "^^^^Sodium"], false, "Sodium"),
            (["A^Test^L", "A^Test^L^2823-3^Potassium^LN"], true, "A"),
            (["^Test", "^Test^^2823-3^Potassium^LN"], true, "Test"),
            (["K^Kalium", "K^Kalium^L"], true, "K"),
            (["K^Kalium", "K^Kalium^99LAB"], false, "K"),
            (["K^Kalium", "K^Kalium^LN"], false, "K"),
            (["^Kalium", "^Natrium"], false, "Natrium"),
        ] {
            let results = tests.map(|test| format!("OBX|1|NM|{test}||5.4|mmol/L|||||F\r"));
            let text = format!(
                "MSH|^~\\&|LAB|NORTHLAB\rOBR|1||F-1|A^Panel^L\r{}",
                results.concat()
            );
            let message = lex(&text, Charset::Ascii)
                .expect("the message lexes")
                .message;
            let found = lines(&message, &Zones::of(&message, None));
            let [first, second] = found.as_slice() else {
                panic!("two results: {tests:?}");
            };
            assert_eq!(is_one, first.of == second.of, "{tests:?}");
            assert_eq!(Some(&code), codes(&message).last(), "{tests:?}");
        }
    }

    // NOTE: HL7 v2.5.1 §7.3: the ORC of OUL_R22 stands after its OBR, and the OBX segments behind an
    // SPM are of the specimen.
    #[test]
    fn a_report_by_specimen_has_its_results_and_the_number_of_its_own_orc() {
        assert_eq!(
            vec![
                (Some(String::from("F-1")), vec![2]),
                (Some(String::from("F-2")), vec![4]),
            ],
            read(
                "OUL^R22^OUL_R22",
                &[
                    "SPM|1|S-1",
                    "OBX|1|NM|3141-9^Volume^LN||5|mL|||||F",
                    "OBR|1|||A^Panel^L",
                    "ORC|RE||F-1",
                    "OBX|1|NM|1111-1^One^LN||1|mmol/L|||||F",
                    "SPM|2|S-2",
                    "OBX|1|NM|3141-9^Volume^LN||6|mL|||||F",
                    "OBR|2||F-2|B^Panel^L",
                    "ORC|RE||F-9",
                    "OBX|1|NM|2222-2^Two^LN||2|mmol/L|||||F",
                ],
            )
        );
    }

    #[test]
    fn the_orc_of_a_report_by_order_is_of_the_obr_after_it() {
        assert_eq!(
            vec![
                (Some(String::from("F-1")), vec![1]),
                (Some(String::from("F-2")), vec![2]),
            ],
            read(
                "ORU^R01^ORU_R01",
                &[
                    "ORC|RE||F-1",
                    "OBR|1|||A^Panel^L",
                    "OBX|1|NM|1111-1^One^LN||1|mmol/L|||||F",
                    "ORC|RE||F-2",
                    "OBR|2|||B^Panel^L",
                    "OBX|1|NM|2222-2^Two^LN||2|mmol/L|||||F",
                ],
            )
        );
    }
}
