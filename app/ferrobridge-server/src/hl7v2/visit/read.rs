// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What one ADT message states about its visit.

use std::collections::BTreeMap;

use ferrobridge_hl7v2::map::convert;
use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::authority::Authority;
use ferrobridge_hl7v2::parse::{Field, Location, Message, Segment};
use jiff::Timestamp;

use crate::hl7v2::times;
use crate::identity::placed::{Digest, Issuer};
use crate::identity::recorded::Recorded;
use crate::identity::visit::{Arrival, Move, Stated, TimeSource, Told, VisitField};

/// What an ADT trigger does to a visit (HL7 v2.4 §3.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// A01 and A04: the patient was admitted, or arrived.
    Open,
    /// A02: the patient was moved.
    Transfer,
    /// A03: the visit ended.
    Discharge,
    /// A08: something about the patient or the visit changed.
    Update,
    /// A06 and A07: an outpatient was admitted, or an inpatient became an outpatient.
    Reclass {
        /// Whether the patient was admitted (A06).
        admits: bool,
    },
    /// A11: the A01 or A04 is cancelled.
    CancelOpen,
    /// A12: the A02 is cancelled.
    CancelTransfer,
    /// A13: the A03 is cancelled.
    CancelDischarge,
}

/// What a message does to one part of a visit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Edit {
    /// The part takes the value the message's `Encounter` holds.
    Take,
    /// The part takes this time, a FHIR `dateTime`.
    Time {
        /// The time.
        text: String,
        /// Where it was read from.
        source: TimeSource,
    },
    /// The part holds nothing from now on.
    Clear,
}

/// What one message states about its visit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    /// What the message does.
    pub trigger: Trigger,
    /// Whether it admits the patient (A01), which an arrival (A04) does not.
    pub is_admission: bool,
    /// When its event was recorded, which orders the messages of one visit.
    pub at: Recorded,
    /// What it does to each part it names.
    pub edits: BTreeMap<VisitField, Edit>,
    /// When its event took place, `None` when EVN does not say it.
    pub event: Option<Told>,
    /// The digest of the place it names, once the store has made one.
    pub ward: Option<Digest>,
}

impl Said {
    /// Returns the time the message gives `field`, `None` when it gives none.
    #[must_use]
    pub fn told(&self, field: VisitField) -> Option<Told> {
        match self.edits.get(&field)? {
            Edit::Time { text, source } => Some(Told {
                at: self.at,
                text: text.clone(),
                source: *source,
            }),
            Edit::Take | Edit::Clear => None,
        }
    }

    /// Returns how the message names a place.
    const fn by(&self) -> Arrival {
        match self.trigger {
            Trigger::Open if self.is_admission => Arrival::Admitted,
            Trigger::Open => Arrival::Arrived,
            Trigger::Transfer => Arrival::Transferred,
            Trigger::Reclass { .. } => Arrival::Reclassed,
            Trigger::CancelTransfer => Arrival::Returned,
            _ => Arrival::Named,
        }
    }

    /// Returns the PV1-44 of the message.
    #[must_use]
    pub fn stated(&self) -> Option<Stated> {
        let told = self.told(VisitField::Start);
        let told = told.filter(|told| told.source == TimeSource::Stated)?;
        let is_open = self.trigger == Trigger::Open;
        let by = if is_open { self.by() } else { Arrival::Named };
        Some(Stated { by, told })
    }

    /// Returns when the message says its event happened, and nothing of the place it names.
    #[must_use]
    pub fn as_move(&self) -> Move {
        let by = self.by();
        // The PV1-44 of an A07 is no time of its own.
        let is_release = self.trigger == Trigger::Reclass { admits: false };
        let stated = self.stated().filter(|_| !is_release);
        Move {
            at: self.at,
            happened: self.happened(),
            since: self.event.clone().filter(|_| by.is_event()),
            by,
            ward: None,
            stated: stated.map(|stated| stated.told.text),
        }
    }

    /// Returns when the event took place (EVN-6, or the PV1-45 of an A03), or was recorded
    /// when nothing names an instant for it.
    #[must_use]
    pub fn happened(&self) -> Timestamp {
        let event = self.event.as_ref();
        let is_occurred = event.is_some_and(|told| told.source == TimeSource::Occurred);
        let ended = self.told(VisitField::End);
        let ended = ended.filter(|_| self.trigger == Trigger::Discharge && !is_occurred);
        let told = ended.as_ref().or(event);
        told.and_then(|told| told.text.parse().ok())
            .unwrap_or(self.at.event())
    }

    /// Returns when the transfer an A12 cancels happened, `None` when EVN-6 does not
    /// say it.
    ///
    /// A sender that writes the time of the cancel itself there names no transfer.
    #[must_use]
    pub fn cancelled_at(&self) -> Option<Timestamp> {
        let told = self.event.as_ref()?;
        // NOTE: a time that is no instant, such as a day alone, tells no transfer apart.
        let of = told.text.parse::<Timestamp>().ok()?;
        (told.source == TimeSource::Occurred && of < self.at.event()).then_some(of)
    }
}

/// Why a message of a visit trigger tells of no visit to store.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NoVisit {
    /// The message has no PV1, or one that is there for its form alone
    /// (PV1-2 `N`, "Not Applicable").
    #[error("the message carries no visit")]
    Absent,
    /// The visit is planned (PV1-2 `P`, "Preadmit").
    #[error("PV1-2 says that the visit is planned")]
    Planned,
    /// The message does not number its visit.
    #[error("PV1-19 names no visit number, so no later message could find the visit")]
    Unnumbered,
}

/// Why what a message states about its visit cannot be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Unreadable {
    /// Neither EVN-2 nor MSH-7 names an instant.
    #[error(
        "neither EVN-2 nor MSH-7 names an instant, so the message has no place among the others of its visit"
    )]
    Unordered,
    /// A time of the visit is no time.
    #[error("{segment}-{field} holds no time the visit could take")]
    Time {
        /// The segment.
        segment: &'static str,
        /// The field.
        field: usize,
    },
}

/// The field each part of a visit is read from, but its two times.
const FIELDS: [(VisitField, &str, usize); 8] = [
    (VisitField::Class, "PV1", 2),
    (VisitField::Place, "PV1", 3),
    (VisitField::AdmissionType, "PV1", 4),
    (VisitField::Attending, "PV1", 7),
    (VisitField::Referring, "PV1", 8),
    (VisitField::Consulting, "PV1", 9),
    (VisitField::Facility, "PV1", 39),
    (VisitField::Reason, "PV2", 3),
];

/// Whether the composition of a visit is made from `field` of `segment`: a part of it, its
/// number (PV1-19), its start (PV1-44) or its end (PV1-45).
#[must_use]
pub fn is_read(segment: &str, field: usize) -> bool {
    let is_part =
        |(_, id, position): &(VisitField, &str, usize)| (*id, *position) == (segment, field);
    FIELDS.iter().any(is_part) || (segment == "PV1" && [19, 44, 45].contains(&field))
}

/// Returns what `message` does to a visit, `None` for a message that is no
/// visit trigger.
#[must_use]
pub fn trigger(message: &Message) -> Option<Trigger> {
    if message.message_type(1) != Some("ADT") {
        return None;
    }
    match message.message_type(2)? {
        "A01" | "A04" => Some(Trigger::Open),
        "A02" => Some(Trigger::Transfer),
        "A03" => Some(Trigger::Discharge),
        "A06" => Some(Trigger::Reclass { admits: true }),
        "A07" => Some(Trigger::Reclass { admits: false }),
        "A08" => Some(Trigger::Update),
        "A11" => Some(Trigger::CancelOpen),
        "A12" => Some(Trigger::CancelTransfer),
        "A13" => Some(Trigger::CancelDischarge),
        _ => None,
    }
}

/// The field of MRG with the number the visit had before.
pub(super) const PRIOR_VISIT: usize = 5;

/// The events of a visit that the bridge does not take (HL7 v2.5.1 §3.3): what is
/// planned or pending, a leave, the tracking of a patient, a change of a doctor alone,
/// and the cancels of these.
const NOT_TAKEN: [&str; 18] = [
    "A05", "A09", "A10", "A14", "A15", "A16", "A21", "A22", "A25", "A26", "A27", "A32", "A33",
    "A38", "A52", "A53", "A54", "A55",
];

/// Whether `message` tells of an event of a visit that changes none here.
pub(super) fn is_not_taken(message: &Message) -> bool {
    message.message_type(1) == Some("ADT")
        && (message.message_type(2)).is_some_and(|event| NOT_TAKEN.contains(&event))
}

/// Returns the field of MRG that gives the visit of `message` another number before.
///
/// It is the prior visit (MRG-5), or the prior account (MRG-3) when that is the number of
/// neither the visit (PV1-19) nor its account (PID-18). `is_known` says that the bridge
/// holds a visit under PV1-19: the message is about that one then, whatever its account was.
// NOTE: HL7 v2.5.1 §3.3.6: "If an MRG segment is included, the MRG-3 ... contains the old
// account number", and PID-18 the new one.
#[must_use]
pub fn renumbered(message: &Message, is_known: bool) -> Option<usize> {
    let of = |id: &str, field: usize| segment(message, id).and_then(|one| identified(one, field));
    let visit = of("PV1", 19);
    if let Some(prior) = of("MRG", PRIOR_VISIT) {
        let is_its_own = visit.is_some_and(|visit| is_one_visit(visit, prior));
        return (!is_its_own).then_some(PRIOR_VISIT);
    }
    let (_, prior) = of("MRG", 3).filter(|_| !is_known)?;
    let mut own = [visit, of("PID", 18)].into_iter().flatten();
    let is_its_own = own.any(|(_, id)| is_one_text(id, prior));
    (!is_its_own).then_some(3)
}

/// Whether `one` and `other` are the same text, whose trailing blanks say nothing.
// NOTE: HL7 v2.5.1 §2.A.1.74: an `ST` is "left justified with trailing blanks optional".
fn is_one_text(one: &str, other: &str) -> bool {
    one.trim_end_matches(' ') == other.trim_end_matches(' ')
}

/// Whether two visit numbers are the same one: two authorities named in the same way can
/// each have given it.
fn is_one_visit(one: (Option<Authority<'_>>, &str), other: (Option<Authority<'_>>, &str)) -> bool {
    let is_one_authority = match (one.0, other.0) {
        (Some(Authority::Universal { id, .. }), Some(Authority::Universal { id: before, .. }))
        | (Some(Authority::Namespace(id)), Some(Authority::Namespace(before))) => {
            is_one_text(id, before)
        }
        _ => true,
    };
    is_one_authority && is_one_text(one.1, other.1)
}

/// Returns the visit number of `message` with who assigned it.
///
/// `sender` is its application and its facility, as the message's route names them.
///
/// # Errors
///
/// Returns [`NoVisit`] for a message that carries no visit, plans one or does
/// not number it.
pub fn number<'a>(
    message: &'a Message,
    sender: (&'a str, &'a str),
) -> Result<(Issuer<'a>, &'a str), NoVisit> {
    let visit = segment(message, "PV1").ok_or(NoVisit::Absent)?;
    // NOTE: HL7 v2.4 table 0004: `N` "is used only in cases where the PV1 segment itself is not
    // applicable", and `P` is Preadmit, which the v2-to-FHIR guide maps to a planned encounter.
    match visit.text(2) {
        Some("N") => return Err(NoVisit::Absent),
        Some("P") => return Err(NoVisit::Planned),
        _ => {}
    }
    let (authority, id) = identified(visit, 19).ok_or(NoVisit::Unnumbered)?;
    Ok((Issuer::of(authority, sender), id))
}

/// Returns the number a visit had before `message` gave it the one in PV1-19 (MRG-5), with
/// who assigned it: `issuer`, that of PV1-19, when the field names nobody.
#[must_use]
pub fn prior<'a>(
    message: &'a Message,
    issuer: Issuer<'a>,
    sender: (&'a str, &'a str),
) -> Option<(Issuer<'a>, &'a str)> {
    let (authority, id) = identified(segment(message, "MRG")?, PRIOR_VISIT)?;
    let named = authority.map(|authority| Issuer::of(Some(authority), sender));
    Some((named.unwrap_or(issuer), id))
}

/// Returns the first number in `field` of `segment` with who assigned it, `None` when it
/// holds none.
fn identified(segment: &Segment, field: usize) -> Option<(Option<Authority<'_>>, &str)> {
    let number = segment.field(field)?.repetitions().first()?;
    let part = |component: usize, subcomponent: usize| {
        number
            .component(component)
            .and_then(|component| component.subcomponent(subcomponent))
    };
    Some((Authority::of(|place| part(4, place)), part(1, 1)?))
}

/// Returns what `message`, whose trigger is `trigger`, states about its
/// visit.
///
/// # Errors
///
/// Returns [`Unreadable`] when the message names no instant to order it by,
/// or an admit or discharge time that is none.
pub fn said(message: &Message, trigger: Trigger, zones: &Zones<'_>) -> Result<Said, Unreadable> {
    let at = times::recorded(message, zones).ok_or(Unreadable::Unordered)?;
    let mut edits = BTreeMap::new();
    for (part, id, position) in FIELDS {
        let field = segment(message, id).and_then(|segment| segment.field(position));
        if let Some(edit) = field.and_then(edit) {
            edits.insert(part, edit);
        }
    }
    if let Some(start) = start(message, trigger, zones)? {
        edits.insert(VisitField::Start, start);
    }
    if let Some(end) = end(message, trigger, zones)? {
        edits.insert(VisitField::End, end);
    }
    if let Some(death) = death(message, zones)? {
        edits.insert(VisitField::Death, death);
    }
    let event = match event_time(message, zones) {
        Ok(Some(Edit::Time { text, source })) => Some(Told { at, text, source }),
        // The time of a transfer is what orders it, so one that is none refuses it.
        Err(unreadable) if trigger == Trigger::Transfer => return Err(unreadable),
        _ => None,
    };
    Ok(Said {
        trigger,
        is_admission: message.message_type(2) == Some("A01"),
        at,
        edits,
        event,
        ward: None,
    })
}

/// Returns the first segment of `message` with id `id`.
fn segment<'a>(message: &'a Message, id: &str) -> Option<&'a Segment> {
    message.segments().iter().find(|segment| segment.id() == id)
}

/// Returns what a field does to the part it holds, `None` when it was not
/// sent.
// NOTE: HL7 v2.4 §2.7: "If no value is sent, (i.e., it is omitted) the old value should remain
// unchanged. If the null value is sent, the old value should be changed to null."
fn edit(field: &Field) -> Option<Edit> {
    if field.is_valued() {
        Some(Edit::Take)
    } else {
        (field.written() == "\"\"").then_some(Edit::Clear)
    }
}

/// Returns the time `text` states, read from `segment`-`field`.
fn time(
    text: &str,
    source: TimeSource,
    (segment, field): (&'static str, usize),
    zones: &Zones<'_>,
) -> Result<Edit, Unreadable> {
    let refused = Unreadable::Time { segment, field };
    let (text, _) = zones.complete(text);
    let converted = convert::primitive("dateTime", &text).map_err(|_no_time| refused)?;
    let text = converted.as_str().ok_or(refused)?.to_owned();
    Ok(Edit::Time { text, source })
}

/// Returns the time the event of `message` took place: EVN-6, or EVN-2
/// without it.
// NOTE: HL7 v2.4 §3.4.3.44 and §3.4.3.45: PV1-44 and PV1-45 are "to be used if the event
// date/time is different", and the A01 of §3.5.1 has its admission in EVN-2 alone.
fn event_time(message: &Message, zones: &Zones<'_>) -> Result<Option<Edit>, Unreadable> {
    let Some(event) = segment(message, "EVN") else {
        return Ok(None);
    };
    match (event.text(6), event.text(2)) {
        (Some(occurred), _) => time(occurred, TimeSource::Occurred, ("EVN", 6), zones).map(Some),
        (None, Some(recorded)) => time(recorded, TimeSource::Recorded, ("EVN", 2), zones).map(Some),
        (None, None) => Ok(None),
    }
}

/// Returns the field that says when the event happened (EVN-6, or EVN-2 without it) when it
/// names its hour and no minute.
#[must_use]
pub fn event_hour(message: &Message) -> Option<Location> {
    let event = segment(message, "EVN")?;
    let field = if event.text(6).is_some() { 6 } else { 2 };
    let text = event.text(field)?;
    convert::is_hour_alone("dateTime", text).then(|| Location::segment("EVN", 1).with_field(field))
}

/// Returns what `message` says of the death of the patient: its time, that it
/// took place, or that it did not.
// NOTE: HL7 v2.4 §3.3.3: "To indicate that a patient has expired, use an A03 event with the
// PID-29 ... and PID-30 ... filled in"; the other triggers carry the same two fields.
fn death(message: &Message, zones: &Zones<'_>) -> Result<Option<Edit>, Unreadable> {
    let Some(patient) = segment(message, "PID") else {
        return Ok(None);
    };
    let deleted = |position| {
        patient
            .field(position)
            .is_some_and(|field| edit(field) == Some(Edit::Clear))
    };
    match (patient.text(29), patient.text(30)) {
        (_, Some("N")) => Ok(Some(Edit::Clear)),
        (Some(at), _) => time(at, TimeSource::Stated, ("PID", 29), zones).map(Some),
        (None, Some("Y")) => Ok(Some(Edit::Take)),
        _ if deleted(29) || deleted(30) => Ok(Some(Edit::Clear)),
        _ => Ok(None),
    }
}

/// Returns what `message` says of the start of the visit.
///
/// A null PV1-44 is passed over, since a visit without a start cannot stand
/// (RM EHR IM, `EVENT_CONTEXT.start_time`, `1..1`).
fn start(
    message: &Message,
    trigger: Trigger,
    zones: &Zones<'_>,
) -> Result<Option<Edit>, Unreadable> {
    let stated = segment(message, "PV1").and_then(|visit| visit.text(44));
    match (stated, trigger) {
        (Some(text), _) => time(text, TimeSource::Stated, ("PV1", 44), zones).map(Some),
        (None, Trigger::Open) => event_time(message, zones),
        (None, _) => Ok(None),
    }
}

/// Returns what `message` says of the end of the visit.
fn end(message: &Message, trigger: Trigger, zones: &Zones<'_>) -> Result<Option<Edit>, Unreadable> {
    if trigger == Trigger::CancelDischarge {
        return Ok(Some(Edit::Clear));
    }
    let field = segment(message, "PV1").and_then(|visit| visit.field(45));
    let stated = field.and_then(Field::text);
    match (stated, trigger) {
        (Some(text), _) => time(text, TimeSource::Stated, ("PV1", 45), zones).map(Some),
        (None, Trigger::Discharge) => event_time(message, zones),
        (None, _) => match field.and_then(edit) {
            // A field with a value and no time in it says nothing the visit could take.
            Some(Edit::Take | Edit::Time { .. }) => Err(Unreadable::Time {
                segment: "PV1",
                field: 45,
            }),
            cleared => Ok(cleared),
        },
    }
}

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::parse::lex::lex;

    use super::renumbered;

    /// Returns the field that renumbers the visit `now`, whose MRG-5 is `before`.
    fn of(now: &str, before: &str) -> Option<usize> {
        let visit = format!("PV1|1|I|{}{now}", "|".repeat(16));
        let text = format!(
            "MSH|^~\\&|ADT|NORTHLAB|||20260925100000||ADT^A06^ADT_A06|1|P|2.5.1\r\
             PID|1||10^^^HOSP\rMRG|10^^^HOSP||||{before}\r{visit}\r"
        );
        let lexed = lex(&text, Charset::Ascii).expect("the message lexes");
        renumbered(&lexed.message, true)
    }

    #[test]
    fn one_number_of_two_authorities_is_two_visits() {
        for (now, before) in [
            ("5001^^^WARD", "5001^^^ED"),
            ("5001^^^&2.999.1&ISO", "5001^^^&2.999.2&ISO"),
            ("5002", "5001"),
            ("5001", " 5001"),
        ] {
            assert_eq!(Some(5), of(now, before), "{now} after {before}");
        }
    }

    #[test]
    fn a_number_without_its_authority_or_with_blanks_behind_it_is_the_same_visit() {
        for (now, before) in [
            ("5001^^^WARD", "5001"),
            ("5001", "5001^^^ED"),
            ("5001^^^WARD", "5001  ^^^WARD "),
            ("5001^^^WARD&2.999.1&ISO", "5001^^^WARD"),
        ] {
            assert_eq!(None, of(now, before), "{now} after {before}");
        }
    }
}
