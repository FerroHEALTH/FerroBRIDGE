// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What each OBR of a message says of its results, and the number that names
//! them.
//!
//! The OBX segments after an OBR are its results (HL7 v2.5.1 §7.3.1), and the
//! ones with one observation identifier and sub-ID are one result, which "is
//! replaced or deleted as a unit" (§7.4.2.11). The same test measured at another
//! time (OBX-14) is another result.

use std::collections::BTreeSet;

use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::{Field, Message, Segment};
use jiff::Timestamp;

use super::plan::{Said, Status};
use crate::hl7v2::measured::{Stated, stated};
use crate::hl7v2::times;
use crate::identity::placed::{Digest, Issuer};
use crate::identity::result::Measured;
use crate::identity::store::Store;

/// What the digest of an ordered test is taken for.
const TEST: &str = "placed.result.test";

/// What the digest of a test and its sub-ID is taken for.
const WHAT: &str = "placed.result.what";

/// What the digest of a value is taken for.
const VALUE: &str = "placed.result.value";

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
    let (mut requests, mut results) = (0_usize, 0_usize);
    let mut open = false;
    for (index, segment) in segments.iter().enumerate() {
        match segment.id() {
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
                    test: digest(store, TEST, [written(segment, 4)]),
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
        [identifier(segment).as_str(), written(segment, 4)],
    );
    let valued = segment.field(5).is_some_and(Field::is_valued);
    let value = valued.then(|| {
        digest(
            store,
            VALUE,
            OF_THE_VALUE.map(|field| written(segment, field)),
        )
    });
    let content = |part: usize| -> BTreeSet<Digest> {
        said(segment, &BESIDE)
            .chain(comments.flat_map(|comment| said(comment, &[1])))
            .map(|text| digest(store, CONTENT, [part.to_string(), text]))
            .collect()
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
                at,
            },
        });
        return;
    };
    unit.said.content.extend(content(unit.segments.len()));
    unit.segments.push(sequence);
    unit.said.value = match (unit.said.value.take(), value) {
        (Some(first), Some(next)) => {
            Some(digest(store, VALUE, [first.to_string(), next.to_string()]))
        }
        (one, other) => one.or(other),
    };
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

/// Returns what the message wrote in the field of `segment` at `position`.
fn written(segment: &Segment, position: usize) -> &str {
    segment.field(position).map_or("", Field::written)
}

/// Returns what tells the test of `result` (OBX-3) from another: its code with
/// the code's system, or its name without a code.
fn identifier(result: &Segment) -> String {
    let part = |position| component(result, 3, position).unwrap_or_default();
    match part(1) {
        "" => format!("name:{}", part(2)),
        code => format!("code:{}:{code}{}", code.len(), part(3)),
    }
}

/// Returns the place of the first OBX of `message`, from one, whose status
/// says that an earlier result changes and that is all.
// NOTE: HL7 table 0085, `U`: "Results status change to final without retransmitting results
// already sent as 'preliminary'."
pub(super) fn status_alone(message: &Message) -> Option<usize> {
    let results = message
        .segments()
        .iter()
        .filter(|segment| segment.id() == "OBX");
    (1_usize..)
        .zip(results)
        .find(|(_, result)| result.text(11) == Some("U"))
        .map(|(sequence, _)| sequence)
}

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

/// Returns the name and the written text of each field of `segment` that holds
/// something, leaving out those `beside` names.
///
/// An empty field is left out, since a sender may write the separators of the
/// fields it does not value or leave them away.
fn said<'a>(segment: &'a Segment, beside: &'a [usize]) -> impl Iterator<Item = String> + 'a {
    (1_usize..)
        .zip(segment.fields())
        .filter(|(position, field)| !beside.contains(position) && !field.written().is_empty())
        .map(|(position, field)| format!("{}-{position}={}", segment.id(), field.written()))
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
