// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `Encounter` a message leaves of its visit.
//!
//! A message names some parts of a visit, and the others stay as they stand
//! in the record. So the `Encounter` that is stored takes each part from the
//! message, from the one the record holds, or from neither, as the plan says.
//! The place and the clinicians are read from the message itself: openEHR's
//! `EVENT_CONTEXT.location` is one text, and a `PARTICIPATION` names its
//! party whole, where the v2-to-FHIR guide spreads both over resources of
//! their own. Every code comes as the terminology server translated it. No
//! specification governs the merge: our own design.

use std::collections::BTreeMap;

use ferrobridge_hl7v2::parse::{Message, Repetition};
use fhir_types::codec::Value;

use super::read::Edit;
use crate::hl7v2::origin;
use crate::identity::visit::VisitField;

/// The members a visit's `Encounter` takes from the message whatever it
/// changes: what the resource is, whose it is and the numbers it carries.
const OF_THE_MESSAGE: [&str; 4] = ["resourceType", "meta", "identifier", "subject"];

/// The parts that are one member of the `Encounter` each.
const MEMBERS: [(VisitField, &str); 4] = [
    (VisitField::Class, "class"),
    (VisitField::AdmissionType, "type"),
    (VisitField::Reason, "reasonCode"),
    (VisitField::Facility, "serviceProvider"),
];

/// The part each clinician takes in the visit: the field, and the code of
/// `v3-ParticipationType` the v2-to-FHIR guide writes for it.
const CLINICIANS: [(VisitField, usize, &str); 3] = [
    (VisitField::Attending, 7, "ATND"),
    (VisitField::Referring, 8, "REF"),
    (VisitField::Consulting, 9, "CON"),
];

/// The code system of a clinician's part.
const PARTICIPATION: &str = "http://terminology.hl7.org/CodeSystem/v3-ParticipationType";

/// The components of a `PL` that name a place inside a facility, the ward
/// first (HL7 v2.4 §2.9.29).
const PLACE: [usize; 6] = [1, 2, 3, 8, 7, 9];

/// Returns the `Encounter` that is stored once `edits` are applied: each part
/// they name from `message` and `told`, the `Encounter` its maps wrote, and
/// every other part from `standing`, the one the record holds.
#[must_use]
pub fn merged(
    message: &Message,
    (told, standing): (&Value, Option<&Value>),
    edits: &BTreeMap<VisitField, Edit>,
) -> Value {
    let mut encounter = BTreeMap::new();
    let mut put = |name: &str, value: Option<Value>| {
        if let Some(value) = value {
            encounter.insert(name.to_owned(), value);
        }
    };
    for name in OF_THE_MESSAGE {
        put(name, told.get(name).cloned());
    }
    for (field, name) in MEMBERS {
        let held = standing.and_then(|standing| standing.get(name));
        put(name, part(edits.get(&field), told.get(name), held));
    }
    let place = place(message);
    let held = standing.and_then(|standing| standing.get("location"));
    put(
        "location",
        part(edits.get(&VisitField::Place), place.as_ref(), held),
    );
    put("participant", participants(message, standing, edits));
    let period = period(standing, edits);
    let ended = period.contains_key("end");
    put("period", Some(Value::Object(period)));
    let status = if ended { "finished" } else { "in-progress" };
    put("status", Some(text(status)));
    Value::Object(encounter)
}

/// Returns `value` as a string value.
fn text(value: &str) -> Value {
    Value::String(value.to_owned())
}

/// Returns an object of `members`.
fn object<const N: usize>(members: [(&str, Value); N]) -> Value {
    Value::Object(
        members
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect(),
    )
}

/// Returns what one part holds: what the message says of it when `edit`
/// takes it, nothing when `edit` clears it, and else what stands.
fn part(edit: Option<&Edit>, told: Option<&Value>, held: Option<&Value>) -> Option<Value> {
    match edit {
        Some(Edit::Take) => told.cloned(),
        Some(Edit::Time { text: time, .. }) => Some(text(time)),
        Some(Edit::Clear) => None,
        None => held.cloned(),
    }
}

/// Returns when the visit began and ended.
fn period(standing: Option<&Value>, edits: &BTreeMap<VisitField, Edit>) -> BTreeMap<String, Value> {
    let held = standing.and_then(|standing| standing.get("period"));
    [(VisitField::Start, "start"), (VisitField::End, "end")]
        .into_iter()
        .filter_map(|(field, name)| {
            let held = held.and_then(|period| period.get(name));
            Some((name.to_owned(), part(edits.get(&field), None, held)?))
        })
        .collect()
}

/// Returns the place PV1-3 names as one active location, its valued
/// components in the order a reader looks for them.
fn place(message: &Message) -> Option<Value> {
    let place = visit_field(message, 3)?;
    let parts: Vec<&str> = PLACE
        .into_iter()
        .filter_map(|position| place.component(position)?.subcomponent(1))
        .collect();
    if parts.is_empty() {
        return None;
    }
    let named = object([("display", text(&parts.join(", ")))]);
    let active = object([("location", named), ("status", text("active"))]);
    Some(Value::Array(vec![active]))
}

/// Returns the first repetition of PV1-`position`.
fn visit_field(message: &Message, position: usize) -> Option<&Repetition> {
    message
        .segments()
        .iter()
        .find(|segment| segment.id() == "PV1")?
        .field(position)?
        .repetitions()
        .first()
}

/// Returns the clinicians of the visit, each in its part.
fn participants(
    message: &Message,
    standing: Option<&Value>,
    edits: &BTreeMap<VisitField, Edit>,
) -> Option<Value> {
    let held = standing
        .and_then(|standing| standing.get("participant"))
        .and_then(Value::as_array)
        .unwrap_or_default();
    let mut found = Vec::new();
    for (field, position, code) in CLINICIANS {
        match edits.get(&field) {
            Some(Edit::Clear) => {}
            Some(_) => found.extend(
                visit_field(message, position)
                    .and_then(origin::person)
                    .map(|doctor| participant(code, &doctor)),
            ),
            None => found.extend(held.iter().filter(|part| has_code(part, code)).cloned()),
        }
    }
    (!found.is_empty()).then_some(Value::Array(found))
}

/// Whether `participant` takes the part `code` names.
fn has_code(participant: &Value, code: &str) -> bool {
    let codings = participant
        .get("type")
        .and_then(Value::as_array)
        .unwrap_or_default()
        .iter()
        .filter_map(|kind| kind.get("coding").and_then(Value::as_array))
        .flatten();
    codings
        .into_iter()
        .any(|coding| coding.get("code").and_then(Value::as_str) == Some(code))
}

/// Returns `doctor` as the participant that takes the part `code` names.
fn participant(code: &str, doctor: &crate::facade::engine::Composer) -> Value {
    let coding = object([("system", text(PARTICIPATION)), ("code", text(code))]);
    let mut individual = BTreeMap::from([(String::from("display"), text(&doctor.name))]);
    if let Some(id) = &doctor.id {
        let identifier = object([("system", text(&id.namespace)), ("value", text(&id.id))]);
        individual.insert(String::from("identifier"), identifier);
    }
    object([
        (
            "type",
            Value::Array(vec![object([("coding", Value::Array(vec![coding]))])]),
        ),
        ("individual", Value::Object(individual)),
    ])
}
