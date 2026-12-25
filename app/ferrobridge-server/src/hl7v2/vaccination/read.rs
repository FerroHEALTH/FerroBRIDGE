// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What each RXA of a vaccination message says, and the number that names it.
//!
//! The segments of one vaccination stand between its ORC and the next one
//! (HL7 v2.5.1 §4.17.6, `VXU_V04`), so the order number of the ORC before an
//! RXA is that vaccination's.

use std::borrow::Cow;

use ferrobridge_hl7v2::map::convert;
use ferrobridge_hl7v2::parse::{Field, Message, Repetition, Segment};
use jiff::Timestamp;

use super::plan::{Action, Said};
use crate::identity::placed::Issuer;
use crate::identity::store::Store;
use crate::identity::vaccination::Digest;

/// What the digest of a vaccine and its day is taken for.
const WHAT: &str = "placed.vaccination.what";

/// What the digest of all a message says of a vaccination is taken for.
const CONTENT: &str = "placed.vaccination.content";

/// The characters of a v2 time stamp that name the day.
const DAY: usize = 8;

/// The completion statuses of a vaccination that was not given (RXA-20, HL7
/// table 0322): refused, and not administered.
const NOT_GIVEN: [&str; 2] = ["RE", "NA"];

/// The RXA fields that say something of the message and nothing of the
/// vaccination: the two counters (RXA-1, RXA-2), the action (RXA-21) and when
/// the sender's system took it in (RXA-22).
const OF_THE_MESSAGE: [usize; 4] = [1, 2, 21, 22];

/// One RXA of a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Administration<'a> {
    /// Its place among the message's RXA segments, from one.
    pub sequence: usize,
    /// The filler order number of its ORC with who issued it, `None` when the
    /// message numbers it not. The number of one that was not given has its
    /// patient beside it.
    pub number: Option<(Issuer<'a>, Cow<'a, str>)>,
    /// What it says.
    pub said: Said,
}

/// Returns each RXA of `message`, in message order, or `None` when MSH-7
/// names no instant to order the message by.
///
/// `sender` is the sending application and facility, as the message's route
/// names them, and `store` takes the digests.
#[must_use]
pub fn administrations<'a>(
    message: &'a Message,
    sender: (&'a str, &'a str),
    store: &dyn Store,
) -> Option<Vec<Administration<'a>>> {
    let at = instant(message.header()?.text(7)?)?;
    let patient = message
        .segments()
        .iter()
        .find(|segment| segment.id() == "PID")
        .and_then(|segment| segment.field(3))
        .map_or("", Field::written);
    let mut found = Vec::new();
    let mut order: Option<&'a Segment> = None;
    let segments = message.segments();
    for (index, segment) in segments.iter().enumerate() {
        match segment.id() {
            "ORC" => order = Some(segment),
            "RXA" => {
                let beside = segments
                    .iter()
                    .skip(index.saturating_add(1))
                    .take_while(|next| !matches!(next.id(), "ORC" | "RXA"))
                    .filter(|next| matches!(next.id(), "RXR" | "OBX" | "NTE"));
                found.push(Administration {
                    sequence: found.len().saturating_add(1),
                    number: order
                        .and_then(|order| number(order, sender))
                        .map(|(issuer, number)| (issuer, named(number, segment, patient))),
                    said: Said {
                        action: action(segment),
                        what: digest(store, WHAT, [code(segment), day(segment)]),
                        content: digest(store, CONTENT, said(segment).chain(beside.flat_map(said))),
                        at,
                    },
                });
            }
            _ => {}
        }
    }
    Some(found)
}

/// Returns what `number` names `administration` of `patient` by.
///
/// Nothing was dispensed for a vaccination that was not given, so its order has
/// no number of its own and senders give all of them one, `9999` in the guide of
/// the CDC. Its patient stands beside it, or the number would name a vaccination
/// of somebody else. No specification governs that: our own design.
fn named<'a>(number: &'a str, administration: &Segment, patient: &str) -> Cow<'a, str> {
    let given = administration.text(18).is_none()
        && !administration
            .text(20)
            .is_some_and(|code| NOT_GIVEN.contains(&code));
    if given {
        Cow::Borrowed(number)
    } else {
        Cow::Owned(format!("{}:{number}{patient}", number.len()))
    }
}

/// Returns what `administration` does (RXA-21).
// NOTE: HL7 v2.5.1 §4.14.7.21, table 0323: a record without an action code is a new one.
fn action(administration: &Segment) -> Action {
    match administration.text(21) {
        Some("U") => Action::Update,
        Some("D") => Action::Delete,
        _ => Action::Add,
    }
}

/// Returns the vaccine of `administration`: its code (RXA-5.1), or its name
/// without one.
fn code(administration: &Segment) -> &str {
    let part = |position: usize| {
        administration
            .field(5)?
            .repetitions()
            .first()?
            .component(position)?
            .subcomponent(1)
    };
    part(1).or_else(|| part(2)).unwrap_or_default()
}

/// Returns the day of `administration` (RXA-3).
fn day(administration: &Segment) -> &str {
    let given = administration.text(3).unwrap_or_default();
    given.get(..DAY).unwrap_or(given)
}

/// Returns what `segment` says of the vaccination: the name and the written
/// text of each field that holds something.
///
/// An empty field is left out, since a sender may write the separators of the
/// fields it does not value or leave them away.
fn said(segment: &Segment) -> impl Iterator<Item = String> {
    let administration = segment.id() == "RXA";
    (1_usize..)
        .zip(segment.fields())
        .filter(move |(position, field)| {
            let of_the_message = administration && OF_THE_MESSAGE.contains(position);
            !of_the_message && !field.written().is_empty()
        })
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

/// Returns the filler order number of `order` (ORC-3, `EI`) with who issued
/// it: its universal id, its namespace, or the sender.
fn number<'a>(
    order: &'a Segment,
    (application, facility): (&'a str, &'a str),
) -> Option<(Issuer<'a>, &'a str)> {
    let number: &'a Repetition = order.field(3)?.repetitions().first()?;
    let part = |position: usize| number.component(position)?.subcomponent(1);
    let id = part(1)?;
    let issuer = match (part(2), part(3)) {
        (_, Some(id)) => Issuer::Universal {
            id,
            kind: part(4).unwrap_or_default(),
        },
        (Some(id), None) => Issuer::Namespace { id, facility },
        (None, None) => Issuer::Sender {
            application,
            facility,
        },
    };
    Some((issuer, id))
}

/// Returns the instant `text`, a v2 time stamp, names.
fn instant(text: &str) -> Option<Timestamp> {
    let converted = convert::primitive("dateTime", text).ok()?;
    converted.as_str()?.parse().ok()
}
