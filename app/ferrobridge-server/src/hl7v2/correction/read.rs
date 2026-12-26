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

use std::collections::BTreeSet;

use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::{Field, Message, Segment};
use jiff::Timestamp;

use super::plan::{Said, Status};
use crate::hl7v2::layout::Layout;
use crate::hl7v2::measured::{Stated, stated};
use crate::hl7v2::times;
use crate::identity::placed::{Digest, Issuer};
use crate::identity::result::{Mark, Measured};
use crate::identity::store::Store;

/// What the digest of an ordered test is taken for.
const TEST: &str = "placed.result.test";

/// What the digest of a test and its sub-ID is taken for.
const WHAT: &str = "placed.result.what";

/// What the digest of a value is taken for.
const VALUE: &str = "placed.result.value";

/// What the digest of the device that measured a result is taken for.
const DEVICE: &str = "placed.result.device";

/// What the digest of all a message says of a result is taken for.
const CONTENT: &str = "placed.result.content";

/// What the digest of a time is taken for.
const TIME: &str = "placed.result.time";

/// The fields of an OBX that are its value: the type (OBX-2), the value
/// (OBX-5) and the unit (OBX-6).
const OF_THE_VALUE: [usize; 3] = [2, 5, 6];

/// The fields of an OBX that say nothing of the result: the counter (OBX-1),
/// and the status (OBX-11) and the time (OBX-14), which are read on their own.
const BESIDE: [usize; 3] = [1, 11, 14];

/// The fields of an OBX a reader judges the value by: the reference range
/// (OBX-7), the flags (OBX-8) and the method (OBX-17).
const READ: [usize; 3] = [7, 8, 17];

/// One result of an order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unit {
    /// The place of each of its OBX segments among those of the message, from
    /// one.
    pub segments: Vec<usize>,
    /// When it was measured, `None` when nobody states it.
    pub measured: Option<Measured>,
    /// The code of the test (OBX-3.1), or its name without one.
    pub code: String,
    /// What it says.
    pub said: Said,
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
    /// Its results, in message order.
    pub units: Vec<Unit>,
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
    let segments = message.segments();
    let mut orders: Vec<Order<'a>> = Vec::new();
    let mut control: Option<&'a Segment> = None;
    let measured = stated(message, zones);
    let layout = Layout::of(message);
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
                    units: Vec::new(),
                });
            }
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
                    .and_then(|place| measured.get(place)?.as_ref())
                    .map(|time| measured_at(store, time));
                add(order, store, (segment, comments), (results, time, at));
            }
            _ => {}
        }
    }
    orders.retain(|order| !order.units.is_empty());
    orders
}

/// Adds the result `segment` with its `comments` to `order`: a unit of its own,
/// or a further part of the unit of the same test, sub-ID and time.
fn add<'a>(
    order: &mut Order<'_>,
    store: &dyn Store,
    (segment, comments): (&'a Segment, impl Iterator<Item = &'a Segment>),
    (sequence, measured, at): (usize, Option<Measured>, Option<Timestamp>),
) {
    let what = digest(
        store,
        WHAT,
        [identifier(segment, 3).as_str(), written(segment, 4)],
    );
    let valued = segment.field(5).is_some_and(Field::is_valued);
    let value = valued.then(|| {
        digest(
            store,
            VALUE,
            OF_THE_VALUE.map(|field| written(segment, field)),
        )
    });
    let comments: Vec<String> = comments
        .flat_map(|comment| named(comment).filter(|(position, _)| *position != 1))
        .map(|(_, text)| text)
        .collect();
    let taken = |part: usize, wanted: &dyn Fn(usize) -> bool| -> BTreeSet<Digest> {
        named(segment)
            .filter(|(position, _)| wanted(*position))
            .map(|(_, text)| text)
            .chain(comments.iter().cloned())
            .map(|text| digest(store, CONTENT, [part.to_string(), text]))
            .collect()
    };
    let content = |part| taken(part, &|position| !BESIDE.contains(&position));
    let read = |part| taken(part, &|position| READ.contains(&position));
    let device = || {
        let text = written(segment, 18);
        (!text.is_empty()).then(|| digest(store, DEVICE, [text]))
    };
    let status = Status::of(segment.text(11));
    let same = |unit: &&mut Unit| unit.said.what == what && unit.measured == measured;
    let Some(unit) = order.units.iter_mut().find(same) else {
        order.units.push(Unit {
            segments: vec![sequence],
            measured,
            code: code(segment).to_owned(),
            said: Said {
                status,
                what,
                value,
                content: content(0),
                mark: Mark {
                    device: device(),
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
    let mark = &mut unit.said.mark;
    mark.read.extend(read(part));
    mark.device = mark.device.take().or_else(device);
    unit.said.value = both(store, unit.said.value.take(), value);
    // One part that corrects makes the unit a correction, and one that is open keeps it open.
    unit.said.status = match (unit.said.status, status) {
        (Status::Corrects, _) | (_, Status::Corrects) => Status::Corrects,
        (Status::Open, _) | (_, Status::Open) => Status::Open,
        (Status::Absent, Status::Absent) => Status::Absent,
        (Status::Final | Status::Absent, Status::Final | Status::Absent) => Status::Final,
    };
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

/// Returns the digest of a value in two parts, or of the one part there is.
fn both(store: &dyn Store, first: Option<Digest>, next: Option<Digest>) -> Option<Digest> {
    match (first, next) {
        (Some(first), Some(next)) => {
            Some(digest(store, VALUE, [first.to_string(), next.to_string()]))
        }
        (one, other) => one.or(other),
    }
}

/// Returns what the message wrote in the field of `segment` at `position`.
fn written(segment: &Segment, position: usize) -> &str {
    segment.field(position).map_or("", Field::written)
}

/// Returns what tells the test in the `field` of `segment` (OBR-4, OBX-3) from
/// another: its code with the code's system, or its name without a code.
fn identifier(segment: &Segment, field: usize) -> String {
    let part = |position| component(segment, field, position).unwrap_or_default();
    match part(1) {
        "" => format!("name:{}", part(2)),
        code => format!("code:{}:{code}{}", code.len(), part(3)),
    }
}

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

/// Returns the code of the test of `result`, or its name without one.
fn code(result: &Segment) -> &str {
    component(result, 3, 1)
        .or_else(|| component(result, 3, 2))
        .unwrap_or_default()
}

/// Returns the component at `position` of the first repetition of the field of
/// `segment` at `field`.
fn component(segment: &Segment, field: usize, position: usize) -> Option<&str> {
    segment
        .field(field)?
        .repetitions()
        .first()?
        .component(position)?
        .subcomponent(1)
}

/// Returns the position of each field of `segment` that holds something, with
/// its name and its written text.
///
/// An empty field is left out, since a sender may write the separators of the
/// fields it does not value or leave them away.
fn named(segment: &Segment) -> impl Iterator<Item = (usize, String)> + '_ {
    (1_usize..)
        .zip(segment.fields())
        .filter(|(_, field)| !field.written().is_empty())
        .map(|(position, field)| {
            let text = format!("{}-{position}={}", segment.id(), field.written());
            (position, text)
        })
}

/// Returns the digest of `parts`, each framed by its length.
fn digest(store: &dyn Store, purpose: &str, parts: impl IntoIterator<Item: AsRef<str>>) -> Digest {
    let mut framed = String::new();
    for part in parts {
        let part = part.as_ref();
        framed.push_str(&part.len().to_string());
        framed.push(':');
        framed.push_str(part);
    }
    Digest::of(&store.digest(purpose, &framed))
}

/// Returns the entity identifier (`EI`) in the field of `segment` at
/// `position` with who gave it: its universal id, its namespace, or the sender.
fn number<'a>(
    segment: &'a Segment,
    position: usize,
    (application, facility): (&'a str, &'a str),
) -> Option<(Issuer<'a>, &'a str)> {
    let part = |component| self::component(segment, position, component);
    let id = part(1)?;
    let issuer = match (part(2), part(3)) {
        (_, Some(universal)) => Issuer::Universal {
            id: universal,
            kind: part(4).unwrap_or_default(),
        },
        (Some(namespace), None) => Issuer::Namespace {
            id: namespace,
            facility,
        },
        (None, None) => Issuer::Sender {
            application,
            facility,
        },
    };
    Some((issuer, id))
}

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::map::zone::Zones;
    use ferrobridge_hl7v2::parse::lex::lex;

    use super::orders;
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
