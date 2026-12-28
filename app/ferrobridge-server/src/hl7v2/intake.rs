// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The ADT patient triggers the face stores in the inbound intake.
//!
//! A01, A04, A05 and A08 (IHE ITI-8) and A28 and A31 (IHE ITI-30) store the
//! message's `Patient` as an upsert, and so does a message about a visit that states
//! whether the patient died (HL7 v2.4 §3.3.3: "To indicate that a patient has expired,
//! use an A03 event with the PID-29 ... and PID-30 ... filled in") or cancels the
//! discharge that did ([`crate::hl7v2::death`]); A40 and A47 store the source's own
//! merge statement, the prior identifier of MRG-1 `replaced-by` the
//! identifier of PID-3, which the one handler forwards as Resolve Duplicate.
//! The de-duplication key is MSH-10 and the stamp EVN-2, or MSH-7 without
//! it. Which triggers enter the intake is our own design over the IHE
//! transactions.

#![expect(
    clippy::disallowed_types,
    reason = "this module handles JSON documents whose members take any JSON type at its wire"
)]

use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::{Field, Message, Segment};
use fhir_types::codec::{Object, Value};

use crate::hl7v2::times;
use crate::identity::death::{Death, Detail};
use crate::identity::message::MessageKey;
use crate::identity::subject::identifiers_of;
use crate::identity_source::domains::Domains;
use crate::inbound::event::{Change, DedupeKey, Event};
use crate::inbound::store::Body;
use crate::sources::document::Tenant;

/// The triggers whose `Patient` is stored as an upsert.
const UPSERTS: [&str; 6] = ["A01", "A04", "A05", "A08", "A28", "A31"];

/// The triggers about a visit, whose `Patient` is stored when they state a death
/// or take one back, so the patient index never says another thing than the visit.
const VISITS: [&str; 7] = ["A02", "A03", "A06", "A07", "A11", "A12", "A13"];

/// The details of a patient beside the death, each with the fields of the PID that
/// say it and the members of the `Patient` that hold it.
pub const DETAILS: [(Detail, &[usize], &[&str]); 4] = [
    (Detail::Name, &[5], &["name"]),
    (Detail::BirthDate, &[7], &["birthDate"]),
    (Detail::Sex, &[8], &["gender"]),
    (
        Detail::BirthOrder,
        &[24, 25],
        &["multipleBirthBoolean", "multipleBirthInteger"],
    ),
];

/// PID-29, the patient death date and time.
pub const PID_29: usize = 29;

/// PID-30, the patient death indicator.
pub const PID_30: usize = 30;

/// `Patient.deceasedBoolean`, PID-30.
const DECEASED: &str = "deceasedBoolean";

/// `Patient.deceasedDateTime`, PID-29.
const DECEASED_AT: &str = "deceasedDateTime";

/// The explicit null: the sender deletes the value (HL7 v2.4 §2.7).
const NULL: &str = "\"\"";

/// The triggers that carry the source's own merge statement.
const MERGES: [&str; 2] = ["A40", "A47"];

/// What a patient trigger asks of the intake.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// Register or update the patient.
    Upsert,
    /// The message is about a visit and says whether the patient died.
    Death,
    /// The source merged the prior identifier into the patient.
    Merge,
}

/// One patient event of a message: the identifier system it is stored
/// under as the tenant, the event and the minimised record it carries.
///
/// Its `Debug` hides all three, since each names or describes the patient.
#[derive(Clone, PartialEq, Eq)]
pub struct PatientEvent {
    /// The identifier system of the patient's identifier.
    pub tenant: String,
    /// The event.
    pub event: Event,
    /// The record the worker applies.
    pub patient: Value,
}

/// What a message says of one detail of its patient.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Given {
    /// A value.
    Value,
    /// The sender deletes it.
    Deleted,
    /// Nothing the maps could read.
    Nothing,
}

impl std::fmt::Debug for PatientEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PatientEvent(..)")
    }
}

impl PatientEvent {
    /// Returns the record as the body its event carries.
    #[must_use]
    pub fn body(&self) -> Body {
        Body::new(written(&self.patient))
    }

    /// Returns what `message` says of the detail its `fields` hold, and this record
    /// under one of `members`.
    #[must_use]
    pub fn given(&self, message: &Message, fields: &[usize], members: &[&str]) -> Given {
        if members.iter().any(|name| self.patient.get(name).is_some()) {
            Given::Value
        } else if fields.iter().any(|field| deleted(message, *field)) {
            Given::Deleted
        } else {
            Given::Nothing
        }
    }

    /// Returns the time of the death this record states, a FHIR `dateTime`.
    #[must_use]
    pub fn died_at(&self) -> Option<&str> {
        self.patient.get(DECEASED_AT).and_then(Value::as_str)
    }

    /// Writes into this record the death that `stands`, at its time when one is
    /// known. Without one, a death that a newer message took back leaves the record,
    /// and a statement that the patient is not dead stays.
    pub fn follow(&mut self, stands: Option<&Death>) {
        let Value::Object(patient) = &mut self.patient else {
            return;
        };
        patient.remove(DECEASED_AT);
        if stands.is_some() || patient.get(DECEASED) == Some(&Value::Bool(true)) {
            patient.remove(DECEASED);
        }
        match stands {
            Some(Death { time: Some(time) }) => {
                patient.insert(String::from(DECEASED_AT), Value::String(time.clone()));
            }
            Some(Death { time: None }) => {
                patient.insert(String::from(DECEASED), Value::Bool(true));
            }
            None => {}
        }
    }
}

/// Why a patient trigger names no patient the intake can key, with the
/// field at fault.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{segment}-{field} names no identifier the patient event can be keyed by")]
pub struct Unidentified {
    /// The segment.
    pub segment: &'static str,
    /// The field.
    pub field: usize,
}

/// Returns what `message` asks of the intake, `None` for a message that is
/// no ADT patient trigger.
#[must_use]
pub fn trigger(message: &Message) -> Option<Trigger> {
    if message.message_type(1) != Some("ADT") {
        return None;
    }
    let event = message.message_type(2)?;
    if UPSERTS.contains(&event) {
        Some(Trigger::Upsert)
    } else if MERGES.contains(&event) {
        Some(Trigger::Merge)
    } else if VISITS.contains(&event) && states_death(message) {
        Some(Trigger::Death)
    } else {
        None
    }
}

/// Returns the patient events of `message`, whose maps wrote `bundle`, each
/// patient named in one of `domains`, its source's own.
///
/// An event is a repeat when `key`, the message's own, and its place in the
/// message are the same. It is stamped with when it was recorded, where the
/// message itself says in which zone; the face adds the zone of its sender.
///
/// # Errors
/// Returns [`Unidentified`] when a patient has no identifier in `domains`,
/// when a merge names its patient first in another domain, or when MRG-1
/// names an assigning authority other than the PID-3 it is paired with, so
/// its system is not known.
pub fn events(
    message: &Message,
    bundle: &Value,
    (trigger, domains): (Trigger, &Domains),
    key: &MessageKey,
) -> Result<Vec<PatientEvent>, Unidentified> {
    let zones = Zones::of(message, None);
    let stamp = times::recorded(message, &zones).map(|at| at.event().to_string());
    let patients = patients(bundle);
    let event = |index: usize, tenant: String, entity: String, patient: Value| PatientEvent {
        event: Event {
            change: Change::Upsert,
            tenant: Some(tenant.clone()),
            entity,
            dedupe_key: DedupeKey::of(vec![
                serde_json::Value::from("hl7v2"),
                serde_json::Value::from(key.id()),
                serde_json::Value::from(key.digest()),
                serde_json::Value::from(index),
            ]),
            stamp: stamp.clone(),
        },
        tenant,
        patient,
    };
    match trigger {
        Trigger::Upsert | Trigger::Death => {
            let patient = patients.first().ok_or(PID_3)?;
            let (system, value) = chosen(patient, domains).ok_or(PID_3)?;
            let tenant = tenant_of(&system);
            let mut kept =
                crate::inbound::apply::minimised(&own(patient, domains), &tenant, &value);
            corrected(message, &mut kept);
            Ok(vec![event(0, system, value, kept)])
        }
        Trigger::Merge => {
            let pids = segments(message, "PID");
            let mrgs = segments(message, "MRG");
            if mrgs.is_empty() {
                return Err(MRG_1);
            }
            mrgs.iter()
                .enumerate()
                .map(|(index, mrg)| {
                    let patient = patients.get(index).ok_or(PID_3)?;
                    // NOTE: our own design; MRG-1 is paired with the first PID-3, so that one has to be
                    // in the source's domains, whatever the other repetitions name.
                    let (system, survivor) = identifier(patient)
                        .filter(|(system, _)| domains.holds(system))
                        .ok_or(PID_3)?;
                    let prior = mrg.field(1).and_then(|field| field.repetitions().first());
                    let value = prior
                        .and_then(|cx| cx.component(1))
                        .and_then(|component| component.subcomponent(1))
                        .filter(|value| !value.is_empty())
                        .ok_or(MRG_1)?;
                    let authority = |cx: Option<&ferrobridge_hl7v2::parse::Repetition>| {
                        cx.and_then(|cx| cx.component(4))
                            .map(|component| component.subcomponents().join("&"))
                    };
                    let survivor_cx = pids
                        .get(index)
                        .and_then(|pid| pid.field(3))
                        .and_then(|field| field.repetitions().first());
                    if authority(prior) != authority(survivor_cx) {
                        return Err(MRG_1);
                    }
                    let merged = merge_statement(&system, value, &survivor);
                    Ok(event(index, system, value.to_owned(), merged))
                })
                .collect()
        }
    }
}

/// Returns whether `message` says anything of the patient's death, a value or
/// the explicit null, in PID-29 or PID-30.
fn states_death(message: &Message) -> bool {
    [PID_29, PID_30]
        .into_iter()
        .any(|field| told(message, field).is_some() || deleted(message, field))
}

/// Returns field `field` of the message's PID.
fn pid(message: &Message, field: usize) -> Option<&Field> {
    segments(message, "PID").first()?.field(field)
}

/// Returns the first value of field `field` of the message's PID, `None` when
/// it holds none.
#[must_use]
pub fn told(message: &Message, field: usize) -> Option<&str> {
    let first = pid(message, field)?.repetitions().first()?;
    first.component(1)?.subcomponent(1)
}

/// Whether the sender deletes field `field` of the message's PID.
#[must_use]
pub fn deleted(message: &Message, field: usize) -> bool {
    pid(message, field).is_some_and(|field| field.written() == NULL)
}

/// Ends in `patient` a death whose time PID-29 still repeats when PID-30 says
/// `N`.
fn corrected(message: &Message, patient: &mut Value) {
    let Value::Object(patient) = patient else {
        return;
    };
    // NOTE: HL7 v2.4 §3.4.2.30: "N the patient is not deceased"; the guide's map reads PID-30
    // only without a PID-29, and which of the two wins is our own design.
    if told(message, PID_30) == Some("N") {
        patient.remove(DECEASED_AT);
        patient.insert(String::from(DECEASED), Value::Bool(false));
    }
}

/// PID-3, the patient identifier list.
const PID_3: Unidentified = Unidentified {
    segment: "PID",
    field: 3,
};

/// MRG-1, the prior patient identifier list.
const MRG_1: Unidentified = Unidentified {
    segment: "MRG",
    field: 1,
};

/// Returns the segments of `message` with id `id`, in message order.
fn segments<'a>(message: &'a Message, id: &str) -> Vec<&'a Segment> {
    message
        .segments()
        .iter()
        .filter(|segment| segment.id() == id)
        .collect()
}

/// Returns the `Patient` resources of `bundle`, in entry order.
fn patients(bundle: &Value) -> Vec<&Value> {
    let Some(Value::Array(entries)) = bundle.get("entry") else {
        return Vec::new();
    };
    entries
        .iter()
        .filter_map(|entry| entry.get("resource"))
        .filter(|resource| resource.get("resourceType").and_then(Value::as_str) == Some("Patient"))
        .collect()
}

/// Returns `patient` with its identifiers in `domains` alone, so a sender
/// tells the identity source nothing about the numbers of another.
fn own(patient: &Value, domains: &Domains) -> Value {
    let mut patient = patient.clone();
    if let Value::Object(object) = &mut patient
        && let Some(Value::Array(mut identifiers)) = object.remove("identifier")
    {
        identifiers.retain(|identifier| {
            identifier
                .get("system")
                .and_then(Value::as_str)
                .is_some_and(|system| domains.holds(system))
        });
        object.insert(String::from("identifier"), Value::Array(identifiers));
    }
    patient
}

/// Returns the system and value of the identifier of `patient` in the first
/// of `domains` it carries one in.
fn chosen(patient: &Value, domains: &Domains) -> Option<(String, String)> {
    let identifiers = identifiers_of(patient);
    domains.accepted().iter().find_map(|domain| {
        identifiers
            .iter()
            .find(|(system, value)| *system == Some(domain.as_str()) && !value.is_empty())
            .map(|(_, value)| (domain.clone(), (*value).to_owned()))
    })
}

/// Returns the system and value of the first identifier of `patient` that
/// names both.
fn identifier(patient: &Value) -> Option<(String, String)> {
    let Some(Value::Array(identifiers)) = patient.get("identifier") else {
        return None;
    };
    identifiers.iter().find_map(|identifier| {
        let system = identifier.get("system").and_then(Value::as_str)?;
        let value = identifier.get("value").and_then(Value::as_str)?;
        (!system.is_empty() && !value.is_empty()).then(|| (system.to_owned(), value.to_owned()))
    })
}

/// Returns `patient` written as JSON.
#[expect(
    clippy::expect_used,
    reason = "a codec Value has string keys and numbers read from JSON, so it always writes"
)]
fn written(patient: &Value) -> Vec<u8> {
    serde_json::to_vec(patient).expect("a codec Value should write as JSON")
}

/// Returns the tenant an MLLP patient event is stored under: its identifier
/// system.
fn tenant_of(system: &str) -> Tenant {
    Tenant {
        name: system.to_owned(),
        identifier_system: system.to_owned(),
        credentials: None,
        base: None,
        enabled: true,
    }
}

/// Returns the `Patient` stating that `prior` in `system` is
/// `replaced-by` `survivor` (R4 `link-type`).
fn merge_statement(system: &str, prior: &str, survivor: &str) -> Value {
    let identifier = |value: &str| {
        let mut identifier = Object::new();
        identifier.insert(String::from("system"), Value::String(system.to_owned()));
        identifier.insert(String::from("value"), Value::String(value.to_owned()));
        Value::Object(identifier)
    };
    let mut other = Object::new();
    other.insert(String::from("identifier"), identifier(survivor));
    let mut link = Object::new();
    link.insert(String::from("other"), Value::Object(other));
    link.insert(
        String::from("type"),
        Value::String(String::from("replaced-by")),
    );
    let mut patient = Object::new();
    patient.insert(
        String::from("resourceType"),
        Value::String(String::from("Patient")),
    );
    patient.insert(
        String::from("identifier"),
        Value::Array(vec![identifier(prior)]),
    );
    patient.insert(
        String::from("link"),
        Value::Array(vec![Value::Object(link)]),
    );
    Value::Object(patient)
}
