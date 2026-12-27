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

use ferrobridge_hl7v2::parse::{Component, Message, Repetition};
use fhir_types::codec::Value;
use openehr_rm::v1_2::common::generic::party_identified::PartyIdentified;
use openehr_rm::v1_2::common::generic::party_proxy::PartyProxy;
use openehr_rm::v1_2::composition::composition::Composition;
use openehr_rm::v1_2::data_types::text::dv_text::DvText;

use super::read::Edit;
use crate::hl7v2::origin;
use crate::identity::visit::VisitField;

/// The members a visit's `Encounter` takes from the message whatever it
/// changes: what the resource is, whose it is and the numbers it carries.
const OF_THE_MESSAGE: [&str; 4] = ["resourceType", "meta", "identifier", "subject"];

/// The parts that are one member of the `Encounter` each.
const MEMBERS: [(VisitField, &str); 3] = [
    (VisitField::AdmissionType, "type"),
    (VisitField::Reason, "reasonCode"),
    (VisitField::Facility, "serviceProvider"),
];

/// The part each clinician takes in the visit: the field, the code of
/// `v3-ParticipationType` the v2-to-FHIR guide writes for it, and the function
/// the shipped mapping gives the participation.
const CLINICIANS: [(VisitField, usize, &str, &str); 3] = [
    (VisitField::Attending, 7, "ATND", "attender"),
    (VisitField::Referring, 8, "REF", "referrer"),
    (VisitField::Consulting, 9, "CON", "consultant"),
];

/// The code system of a clinician's part.
const PARTICIPATION: &str = "http://terminology.hl7.org/CodeSystem/v3-ParticipationType";

/// The extension of the visit's `Encounter` that holds the death of the patient.
/// FHIR has the death on the `Patient`, which the visit's composition does not
/// hold, so this one is our own design.
pub const DEATH: &str = "https://ferrobridge.eu/fhir/StructureDefinition/hl7v2-visit-death";

/// The code system a patient class is translated into.
const ACT_CODE: &str = "http://terminology.hl7.org/CodeSystem/v3-ActCode";

/// The code system of the patient classes (HL7 table 0004).
const PATIENT_CLASS: &str = "http://terminology.hl7.org/CodeSystem/v2-0004";

/// The code system of the admission types (HL7 table 0007).
const ADMISSION_TYPE: &str = "http://terminology.hl7.org/CodeSystem/v2-0007";

/// The components of a `PL` that name a place inside a facility, the ward
/// first (HL7 v2.4 §2.9.29).
const PLACE: [usize; 6] = [1, 2, 3, 8, 7, DESCRIPTION];

/// The component of a `PL` that describes the place in words.
const DESCRIPTION: usize = 9;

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
    put("extension", death(standing, edits));
    let taken = |field| edits.get(&field) == Some(&Edit::Take);
    let class = told
        .get("class")
        .filter(|class| coded(class, &[ACT_CODE, PATIENT_CLASS]));
    let class = match edits.get(&VisitField::Class) {
        Some(Edit::Take) => class
            .cloned()
            .or_else(|| written(message, 2, PATIENT_CLASS)),
        Some(_) => None,
        None => standing.and_then(|standing| standing.get("class")).cloned(),
    };
    put("class", Some(class.unwrap_or_else(unknown_class)));
    if taken(VisitField::Reason) {
        put("reasonCode", told.get("reasonCode").map(readable));
    }
    let admission = told.get("type").and_then(Value::as_array);
    let translated = admission.is_some_and(|concepts| {
        let mut codings = concepts
            .iter()
            .filter_map(|concept| concept.get("coding").and_then(Value::as_array))
            .flatten();
        codings.any(|coding| coded(coding, &[ADMISSION_TYPE]))
    });
    if taken(VisitField::AdmissionType) && !translated {
        let coding = written(message, 4, ADMISSION_TYPE);
        let concept = coding.map(|coding| object([("coding", Value::Array(vec![coding]))]));
        put("type", concept.map(|concept| Value::Array(vec![concept])));
    }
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
    Value::Object(members.map(|(name, value)| (name.to_owned(), value)).into())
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

/// Returns the extension that says the patient died during the visit. A death
/// without its time has a data-absent-reason code in its place, so no time is
/// made up.
fn death(standing: Option<&Value>, edits: &BTreeMap<VisitField, Edit>) -> Option<Value> {
    let (member, value) = match edits.get(&VisitField::Death) {
        Some(Edit::Clear) => return None,
        Some(Edit::Time { text: at, .. }) => ("valueDateTime", text(at)),
        Some(Edit::Take) => ("valueCode", text("unknown")),
        None => {
            let held: Vec<Value> = standing?
                .get("extension")?
                .as_array()?
                .iter()
                .filter(|extension| extension.get("url").and_then(Value::as_str) == Some(DEATH))
                .cloned()
                .collect();
            return (!held.is_empty()).then_some(Value::Array(held));
        }
    };
    Some(Value::Array(vec![object([
        ("url", text(DEATH)),
        (member, value),
    ])]))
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
    let parts = parts(message, visit_field(message, 3)?);
    if parts.is_empty() {
        return None;
    }
    let named = object([("display", text(&parts.join(", ")))]);
    let active = object([("location", named), ("status", text("active"))]);
    Some(Value::Array(vec![active]))
}

/// Returns the valued components of `place`, a PV1-3, in the order a reader looks
/// for them.
pub(super) fn parts(message: &Message, place: &Repetition) -> Vec<String> {
    PLACE
        .into_iter()
        .filter_map(|position| {
            let part = place.component(position)?;
            // NOTE: HL7 v2.5.1 chapter 2, `HD`: HD.2 and HD.3 stand together, so a part with a third
            // subcomponent is an HD, whose name is HD.1. PL.9 is a text in every version.
            if position != DESCRIPTION && part.subcomponent(3).is_some() {
                return part.subcomponent(1).map(str::to_owned);
            }
            whole(message, part)
        })
        .collect()
}

/// Whether `coding` has a code of one of `systems`, by which the shipped mapping
/// tells a class from an admission type when it reads the visit back.
fn coded(coding: &Value, systems: &[&str]) -> bool {
    let system = coding.get("system").and_then(Value::as_str);
    coding.get("code").is_some() && system.is_some_and(|system| systems.contains(&system))
}

/// Returns the patient class of a visit whose messages give none (HL7 table
/// 0004, `U`).
fn unknown_class() -> Value {
    object([
        ("system", text(PATIENT_CLASS)),
        ("code", text("U")),
        ("display", text("Unknown")),
    ])
}

/// Returns `concepts` with every code that names no system as a text, since a
/// code means nothing without its system and openEHR holds none.
fn readable(concepts: &Value) -> Value {
    let concept = |concept: &Value| {
        let codings = concept
            .get("coding")
            .and_then(Value::as_array)
            .unwrap_or_default();
        let (coded, plain): (Vec<_>, Vec<_>) = codings.iter().cloned().partition(|coding| {
            ["system", "code"]
                .iter()
                .all(|name| coding.get(name).is_some())
        });
        let written = concept.get("text").or_else(|| {
            let coding = plain.first()?;
            coding.get("display").or_else(|| coding.get("code"))
        });
        let mut members = BTreeMap::new();
        if let Some(written) = written {
            members.insert(String::from("text"), written.clone());
        }
        if !coded.is_empty() {
            members.insert(String::from("coding"), Value::Array(coded));
        }
        Value::Object(members)
    };
    let concepts = concepts.as_array().unwrap_or_default();
    Value::Array(concepts.iter().map(concept).collect())
}

/// Returns the value of PV1-`position` as the sender wrote it, for one the
/// terminology server translated to nothing. `system` is that of the field's
/// HL7 table, which a site fills with values of its own.
///
/// A value in words alone stands as the table's value too: the record tells a
/// class from an admission type by the table beside the text, and a later
/// message has to find it again. No specification governs it: our own design.
fn written(message: &Message, position: usize, system: &str) -> Option<Value> {
    let field = visit_field(message, position)?;
    let part = |component: usize| whole(message, field.component(component)?);
    // NOTE: HL7 v2.7 chapter 2A, `CWE`: CWE.2 is the text and CWE.9 the original text. A code sent
    // without words is all the sender wrote, and no terminology server knows a site's own.
    let words = part(2).or_else(|| part(9));
    let code = part(1).or_else(|| {
        let words = words.as_deref()?.split_whitespace();
        Some(words.collect::<Vec<_>>().join(" "))
    })?;
    Some(object([
        ("system", text(system)),
        ("code", text(&code)),
        ("display", text(words.as_deref().unwrap_or(&code))),
    ]))
}

/// Returns the text of `part` as the message has it, `None` for an empty one.
///
/// A text has no parts, so a separator in it is a character the sender did not
/// escape.
fn whole(message: &Message, part: &Component) -> Option<String> {
    let subcomponents = part.subcomponents();
    let held = (1..=subcomponents.len()).any(|position| part.subcomponent(position).is_some());
    let separator = message.delimiters().subcomponent.to_string();
    held.then(|| subcomponents.join(&separator))
}

/// Returns the first repetition of PV1-`position`.
pub(super) fn visit_field(message: &Message, position: usize) -> Option<&Repetition> {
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
    for (field, position, code, _) in CLINICIANS {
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

/// Returns the clinicians `composition` holds, each in its part.
///
/// A FHIR read of the visit names each doctor and not the part they take, so a
/// change reads them from the composition itself.
#[must_use]
pub fn clinicians(composition: &Composition) -> Value {
    let held = composition
        .context
        .as_ref()
        .and_then(|context| context.participations.as_ref());
    let found = held.into_iter().flatten().filter_map(|part| {
        let function = match &part.function {
            DvText::DvText(text) => &text.value,
            DvText::DvCodedText(text) => &text.value,
        };
        let (_, _, code, _) = CLINICIANS.into_iter().find(|taken| taken.3 == function)?;
        let PartyProxy::PartyIdentified(PartyIdentified::PartyIdentified(party)) =
            part.performer.as_ref()
        else {
            return None;
        };
        let mut individual = BTreeMap::new();
        if let Some(name) = &party.name {
            individual.insert(String::from("display"), text(name));
        }
        if let Some(id) = party.identifiers.as_ref().and_then(|ids| ids.first()) {
            let mut identifier = BTreeMap::from([(String::from("value"), text(&id.id))]);
            if let Some(issuer) = &id.issuer {
                identifier.insert(String::from("system"), text(issuer));
            }
            individual.insert(String::from("identifier"), Value::Object(identifier));
        }
        Some(taking(code, individual))
    });
    Value::Array(found.collect())
}

/// Whether `message` names somebody by an identifier with its issuer, as the composer
/// of its visit or as a clinician of it.
#[must_use]
pub fn names_a_clinician(message: &Message) -> bool {
    let doctors = CLINICIANS
        .into_iter()
        .filter_map(|(_, position, ..)| origin::person(visit_field(message, position)?));
    origin::clinician(message)
        .into_iter()
        .chain(doctors)
        .any(|one| !one.identifiers.is_empty())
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
    let mut individual = BTreeMap::from([(String::from("display"), text(&doctor.name))]);
    if let Some(id) = &doctor.id {
        let identifier = object([("system", text(&id.namespace)), ("value", text(&id.id))]);
        individual.insert(String::from("identifier"), identifier);
    }
    taking(code, individual)
}

/// Returns the participant `individual` is in the part `code` names.
fn taking(code: &str, individual: BTreeMap<String, Value>) -> Value {
    let coding = object([("system", text(PARTICIPATION)), ("code", text(code))]);
    object([
        (
            "type",
            Value::Array(vec![object([("coding", Value::Array(vec![coding]))])]),
        ),
        ("individual", Value::Object(individual)),
    ])
}
