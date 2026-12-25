// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The Patient Identity Feed message (IHE ITI TF-2 §3.8) the face makes of an
//! ADT patient trigger, for a patient index that is fed over ITI-8.
//!
//! An HL7 v2 message states what changed: "If no value is sent, (i.e., it is
//! omitted) the old value should remain unchanged", and `""` deletes it (HL7
//! v2.4 §2.7). The index completes the change from what the same source said
//! before, so each field goes on as the sender wrote it, in the sender's own
//! delimiters, an empty one empty. What goes on is PID-3, PID-5, PID-7, PID-8,
//! PID-29 and PID-30, and nothing else of the message (GDPR Art 5(1)(c)).
//!
//! ITI-8 has the events A01, A04, A05, A08 and A40 (§3.8.4.1.1, §3.8.4.2.1).
//! The face says every change as A08, "changes to patient demographics", since
//! A03, A28 and A31 have no message there, and a merge as A40. PID-3 names the
//! domain of each identifier by its universal id (§3.8.4.1.3.1). Every time
//! has its zone, since the index orders the messages of one source by EVN-2.
//! That the face writes a message of its own is our own design.

use std::borrow::Cow;

use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::{Message, Segment};
use ferrobridge_hl7v2::write::Writer;
use ferrobridge_hl7v2::write::header::Msh;
use ferrobridge_hl7v2::write::value::{Component, Field, Repetition, Segment as Written};
use jiff::Timestamp;

use crate::hl7v2::times;
use crate::inbound::event::DedupeKey;

/// The HL7 version ITI-8 is written in (ITI TF-2 §3.8.3).
const VERSION: &str = "2.3.1";

/// The character set the message is sent in (HL7 table 0211).
const CHARSET: &str = "UNICODE UTF-8";

/// The explicit null: the value is deleted (HL7 v2.4 §2.7).
const NULL: &str = "\"\"";

/// PID-5, the name.
const NAME: usize = 5;

/// PID-7, the date of birth.
const BIRTH: usize = 7;

/// PID-8, the sex.
const SEX: usize = 8;

/// PID-29, when the patient died.
const DIED_AT: usize = 29;

/// PID-30, whether the patient died.
const DIED: usize = 30;

/// How the feed of one identifier domain names both ends, MSH-3 to MSH-6. The
/// index knows a source by MSH-3 and MSH-4 (§3.8.4.1.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ends {
    /// The sending application and facility.
    pub sending: (String, String),
    /// The receiving application and facility.
    pub receiving: (String, String),
}

/// The identifier of a patient: its system and its value.
pub type Named<'a> = (&'a str, &'a str);

/// Returns the A08 that hands on what `message` says of the patient who has
/// `identifiers`, all of the one domain's source.
///
/// `key` names the event, so a message sent twice has one MSH-10.
#[must_use]
pub fn change(
    message: &Message,
    zones: &Zones<'_>,
    identifiers: &[Named<'_>],
    ends: &Ends,
    key: &DedupeKey,
) -> String {
    let writer = Writer::new(*message.delimiters());
    let mut pid = pid(identifiers);
    for field in [NAME, SEX, DIED] {
        pid.set(field, sent(&writer, message, field));
    }
    for field in [BIRTH, DIED_AT] {
        pid.set(field, zoned(&writer, message, zones, field));
    }
    // NOTE: HL7 v2.4 §3.4.2.30: "N the patient is not deceased"; a PID-29 beside it still repeats a
    // time that no longer holds, so it is deleted (our own design).
    if value(message, DIED) == Some("N") {
        pid.set(DIED_AT, Field::from(NULL));
    }
    let mut segments = opening(message, zones, ("A08", "ADT_A01"), ends, key);
    segments.push(pid);
    segments.push(no_visit());
    writer.message(&segments)
}

/// Returns the A40 that hands on the source's own merge of `prior` into
/// `survivor`, both of `system`.
#[must_use]
pub fn merge(
    message: &Message,
    zones: &Zones<'_>,
    (system, prior, survivor): (&str, &str, &str),
    ends: &Ends,
    key: &DedupeKey,
) -> String {
    let writer = Writer::new(*message.delimiters());
    let mut pid = pid(&[(system, survivor)]);
    pid.set(NAME, sent(&writer, message, NAME));
    let mut segments = opening(message, zones, ("A40", "ADT_A39"), ends, key);
    segments.push(pid);
    segments.push(Written::new("MRG", [Field::from(cx((system, prior)))]));
    writer.message(&segments)
}

/// Returns the MSH and the EVN of the message for `event`, a trigger and its
/// message structure.
fn opening(
    message: &Message,
    zones: &Zones<'_>,
    (trigger, structure): (&str, &str),
    ends: &Ends,
    key: &DedupeKey,
) -> Vec<Written> {
    let message_type: Repetition = ["ADT", trigger, structure].into_iter().collect();
    let msh = Msh {
        sending_application: ends.sending.0.as_str().into(),
        sending_facility: ends.sending.1.as_str().into(),
        receiving_application: ends.receiving.0.as_str().into(),
        receiving_facility: ends.receiving.1.as_str().into(),
        timestamp: stamp(Timestamp::now()).into(),
        message_type: message_type.into(),
        control_id: control_id(key).into(),
        processing_id: message.processing_id().unwrap_or("P").into(),
        version: VERSION.into(),
        charset: CHARSET.into(),
    };
    // NOTE: our own design; an event no zone is known for has no EVN-2, since the index would read
    // a time without one beside times that have one.
    let recorded = times::recorded(message, zones).map_or_else(String::new, stamp);
    vec![
        Written::from(msh),
        Written::new("EVN", [trigger, recorded.as_str()]),
    ]
}

/// Returns `at` as v2 writes an instant, in UTC with its offset.
fn stamp(at: Timestamp) -> String {
    at.strftime("%Y%m%d%H%M%S+0000").to_string()
}

/// Returns the MSH-10 of the event `key`: its first 20 hexadecimal digits,
/// since MSH-10 holds 20 characters (HL7 v2.3.1 §2.24.1.10).
fn control_id(key: &DedupeKey) -> String {
    let bytes = key.as_bytes().iter().take(10);
    let id = bytes.fold(0_u128, |id, byte| (id << 8) | u128::from(*byte));
    format!("{id:020X}")
}

/// Returns a PID that names the patient by `identifiers`.
fn pid(identifiers: &[Named<'_>]) -> Written {
    let mut pid = Written::new("PID", ["1"]);
    pid.set(3, identifiers.iter().copied().map(cx).collect());
    pid
}

/// Returns the PV1 the message structure asks for, of a patient whose visit
/// the feed says nothing of (PV1-2 `N`, "Not Applicable").
fn no_visit() -> Written {
    Written::new("PV1", ["", "N"])
}

/// Returns `value` of the domain `system` as a `CX`, whose assigning authority
/// is the domain's universal id: an OID as `ISO`, any other address as `URI`
/// (ITI TF-2 Appendix Z.9.1).
fn cx((system, value): Named<'_>) -> Repetition {
    let (id, kind) = match system.strip_prefix("urn:oid:") {
        Some(oid) => (oid, "ISO"),
        None => (system, "URI"),
    };
    let authority: Component = ["", id, kind].into_iter().collect();
    [
        Component::from(value),
        Component::from(""),
        Component::from(""),
        authority,
    ]
    .into_iter()
    .collect()
}

/// Returns the first segment `id` of `message`.
fn segment<'m>(message: &'m Message, id: &str) -> Option<&'m Segment> {
    message.segments().iter().find(|held| held.id() == id)
}

/// Returns the first value of PID-`position`, `None` when it holds none.
fn value(message: &Message, position: usize) -> Option<&str> {
    let field = segment(message, "PID")?.field(position)?;
    field.repetitions().first()?.component(1)?.subcomponent(1)
}

/// Returns PID-`position` as the sender wrote it, empty when it is absent.
fn sent(writer: &Writer, message: &Message, position: usize) -> Field {
    segment(message, "PID")
        .and_then(|pid| pid.field(position))
        .and_then(|field| writer.echo(field, message.delimiters()).ok())
        .unwrap_or_default()
}

/// Returns the time of PID-`position` with its zone, and anything that is no
/// time of the day as the sender wrote it.
fn zoned(writer: &Writer, message: &Message, zones: &Zones<'_>, position: usize) -> Field {
    match value(message, position).map(|text| zones.complete(text).0) {
        Some(Cow::Owned(completed)) => Field::from(completed),
        Some(Cow::Borrowed(_)) | None => sent(writer, message, position),
    }
}

/// What an ITI-8 message of the face is about.
#[derive(Clone, PartialEq, Eq)]
pub struct About {
    /// The identifier value the patient was merged into (A40).
    pub merged_into: Option<String>,
    /// Whether it says anything of the patient's death.
    pub death: bool,
}

impl std::fmt::Debug for About {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("About")
            .field("merge", &self.merged_into.is_some())
            .field("death", &self.death)
            .finish()
    }
}

/// Returns what `text`, a message [`change`] or [`merge`] made, is about;
/// `None` when it does not read.
#[must_use]
pub fn about(text: &str) -> Option<About> {
    let read = ferrobridge_hl7v2::parse::lex::lex(text, ferrobridge_hl7v2::decode::Charset::Utf8);
    let message = read.ok()?.message;
    let written = |position: usize| {
        segment(&message, "PID")
            .and_then(|pid| pid.field(position))
            .is_some_and(|field| !field.written().is_empty())
    };
    Some(About {
        merged_into: message
            .message_type(2)
            .filter(|event| *event == "A40")
            .and_then(|_merge| value(&message, 3))
            .map(str::to_owned),
        death: written(DIED_AT) || written(DIED),
    })
}
