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
use ferrobridge_hl7v2::parse::authority::Authority;
use ferrobridge_hl7v2::parse::{Field, Location, Message, Repetition, Segment};
use fhir_types::codec::{Object, Value};

use crate::hl7v2::number::value_of;
use crate::hl7v2::times;
use crate::identity::death::{Death, Detail};
use crate::identity::message::MessageKey;
use crate::identity::subject::identifiers_of;
use crate::identity_source::domains::Domains;
use crate::inbound::bodies::Body;
use crate::inbound::event::{Change, DedupeKey, Event};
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
    /// Whether an operator said of its message that the patient is the one who has the number.
    pub is_said_the_same: bool,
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
    /// Returns the record as the body its event carries, with the patient a merge goes into, and
    /// whether that one is compared: `offers_search` says that the identity source can be asked.
    #[must_use]
    pub fn body(&self, offers_search: bool) -> Body {
        let other = self
            .patient
            .get("link")
            .and_then(Value::as_array)
            .and_then(|links| links.first())
            .and_then(|link| link.get("other"));
        let survivor = other
            .and_then(|other| other.get("identifier"))
            .and_then(|identifier| identifier.get("value"))
            .and_then(Value::as_str);
        Body::new(written(&self.patient))
            .said_the_same(self.is_said_the_same)
            .into_merge(survivor.map(str::to_owned))
            .compared(offers_search && crate::inbound::told::named_survivor(&self.patient).tells())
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
#[error("{segment}-{field} {}", lacks(.segment))]
pub struct Unidentified {
    /// The segment.
    pub segment: &'static str,
    /// The field.
    pub field: usize,
}

/// Returns what the field of `segment` lacks.
fn lacks(segment: &str) -> &'static str {
    if segment == MRG_1.segment {
        "names no prior number to merge, so nobody is merged: it has to be of the assigning authority of a number of PID-3 in the patient_domains of the source, written the same in each part (CX.4), and be another number than that one"
    } else {
        "names no identifier the patient event can be keyed by"
    }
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
/// Returns [`Unidentified`] when a patient has no identifier in `domains`, or
/// when MRG-1 has no other number of the authority that gave PID-3 a number in one
/// of them, so nothing says who ends.
pub fn events(
    message: &Message,
    bundle: &Value,
    (trigger, domains): (Trigger, &Domains),
    key: &MessageKey,
) -> Result<Vec<PatientEvent>, Unidentified> {
    let zones = Zones::of(message, None);
    let stamp = times::recorded(message, &zones).map(|at| at.event().to_string());
    let patients = patients(bundle);
    let is_timed = times::states_when_recorded(message);
    let event = |index: usize, tenant: String, entity: String, mut patient: Value| {
        if is_timed {
            crate::inbound::told::note_timed(&mut patient);
        }
        PatientEvent {
            event: Event {
                change: Change::Upsert,
                tenant: Some(tenant.clone()),
                entity,
                dedupe_key: known_by("hl7v2", key, index),
                stamp: stamp.clone(),
            },
            tenant,
            patient,
            is_said_the_same: false,
        }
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
                    let pair = pair((patient, pids.get(index).copied()), mrg, domains)?;
                    let mut merged = merge_statement(pair.system, pair.prior, pair.survivor);
                    crate::inbound::told::name_survivor(&mut merged, patient);
                    let (system, prior) = (pair.system.to_owned(), pair.prior.to_owned());
                    Ok(event(index, system, prior, merged))
                })
                .collect()
        }
    }
}

/// Returns what the event at `index` of the message `key` is known by when it comes again `as_what`.
pub(super) fn known_by(as_what: &str, key: &MessageKey, index: usize) -> DedupeKey {
    DedupeKey::of(vec![
        serde_json::Value::from(as_what),
        serde_json::Value::from(key.id()),
        serde_json::Value::from(key.digest()),
        serde_json::Value::from(index),
    ])
}

/// The numbers one MRG merges, both of one authority.
struct Pair<'a> {
    /// The identifier system of both, one of the source's domains.
    system: &'a str,
    /// The number of PID-3 that goes on.
    survivor: &'a str,
    /// The number of MRG-1 that ends.
    prior: &'a str,
    /// The repetition of MRG-1 that holds it, from 1.
    place: usize,
}

/// Who gave a number, by what the maps read its system from.
#[derive(Debug, PartialEq, Eq)]
enum Issuer<'a> {
    /// The URI of an ISO or UUID universal id.
    Universal(String),
    /// Every part of any other `HD`: the name alone decides its system, so two
    /// authorities can share the universal id.
    Parts([Option<&'a str>; 3]),
}

/// Returns the assigning authority (CX.4) `cx` names, `None` for none.
fn issuer(cx: &Repetition) -> Option<Issuer<'_>> {
    let hd = cx.component(4)?;
    let authority = Authority::of(|place| hd.subcomponent(place))?;
    Some(match authority.uri() {
        Some(uri) => Issuer::Universal(uri),
        None => Issuer::Parts([1, 2, 3].map(|place| hd.subcomponent(place))),
    })
}

/// Returns the numbers `mrg` merges: of the first of `domains` that numbers
/// `patient`, written from `pid`, and whose authority has a number in MRG-1 too.
///
/// MRG-1 is not mapped, so the system of a prior number is known by its authority
/// alone. A number the PID has from two authorities tells neither apart, and merges
/// nobody: PID-2 and PID-4 are identifiers of the patient too, so what they say of a
/// number of PID-3 counts. A number is never merged into itself.
fn pair<'a>(
    (patient, pid): (&'a Value, Option<&Segment>),
    mrg: &'a Segment,
    domains: &'a Domains,
) -> Result<Pair<'a>, Unidentified> {
    let numbers = |field: usize| {
        let field = pid.and_then(|pid| pid.field(field));
        field.map_or_default(Field::repetitions)
    };
    let priors = mrg.field(1).map_or_default(Field::repetitions);
    let identifiers = identifiers_of(patient);
    let mut refused = PID_3;
    for domain in domains.accepted() {
        let own = identifiers
            .iter()
            .filter(|(system, _)| *system == Some(domain.as_str()));
        for (_, survivor) in own {
            let issuers = |field: usize| {
                let numbers = numbers(field).iter();
                let same = numbers.filter(|cx| value_of(cx) == Some(*survivor));
                same.map(issuer)
            };
            let mut listed = issuers(3);
            let Some(own) = listed.next() else {
                continue;
            };
            // The source names a system for a bare number of PID-3 alone.
            let mut beside = issuers(2).chain(issuers(4)).flatten();
            if listed.any(|other| other != own) || beside.any(|other| Some(other) != own) {
                continue;
            }
            refused = MRG_1;
            let prior = (1_usize..)
                .zip(priors)
                .filter(|(_, cx)| issuer(cx) == own)
                .filter_map(|(place, cx)| Some((place, value_of(cx)?)))
                .find(|(_, prior)| prior != survivor);
            if let Some((place, prior)) = prior {
                return Ok(Pair {
                    system: domain,
                    survivor,
                    prior,
                    place,
                });
            }
        }
    }
    Err(refused)
}

/// Returns the place of each prior number in MRG-1 of `message`, a merge whose
/// maps wrote `bundle`, that [`events`] merges nobody by.
#[must_use]
pub fn unmerged(message: &Message, bundle: &Value, domains: &Domains) -> Vec<Location> {
    let (patients, pids) = (patients(bundle), segments(message, "PID"));
    let mut places = Vec::new();
    for (index, mrg) in segments(message, "MRG").into_iter().enumerate() {
        let Some(patient) = patients.get(index) else {
            continue;
        };
        let Ok(pair) = pair((patient, pids.get(index).copied()), mrg, domains) else {
            continue;
        };
        let priors = mrg.field(1).map_or_default(Field::repetitions);
        let merged = priors.get(pair.place.saturating_sub(1)).map(issuer);
        for (place, cx) in (1_usize..).zip(priors) {
            let is_merged = value_of(cx) == Some(pair.prior) && Some(issuer(cx)) == merged;
            if value_of(cx).is_some() && !is_merged {
                let mut at = Location::segment("MRG", index.saturating_add(1)).with_field(1);
                at.repetition = Some(place);
                places.push(at);
            }
        }
    }
    places
}

/// Returns the place of each number in MRG-1 of `message`, an A06 or A07, that its PID
/// does not have. Such a message changes a visit and merges nobody.
#[must_use]
pub fn prior_beside_a_visit(message: &Message) -> Vec<Location> {
    let mut places = Vec::new();
    if message.message_type(1) != Some("ADT")
        || !matches!(message.message_type(2), Some("A06" | "A07"))
    {
        return places;
    }
    let pids = segments(message, "PID");
    let fields = pids
        .iter()
        .flat_map(|pid| [2, 3, 4].map(|field| pid.field(field)));
    let current: Vec<&Repetition> = fields.flatten().flat_map(Field::repetitions).collect();
    for (index, mrg) in segments(message, "MRG").into_iter().enumerate() {
        let priors = mrg.field(1).map_or_default(Field::repetitions);
        for (place, cx) in (1_usize..).zip(priors) {
            // A number without its authority is taken for the same one with it.
            let is_same = |held: &&Repetition| {
                let (one, other) = (issuer(held), issuer(cx));
                value_of(held) == value_of(cx) && (one.is_none() || other.is_none() || one == other)
            };
            if value_of(cx).is_some() && !current.iter().any(is_same) {
                let mut at = Location::segment("MRG", index.saturating_add(1)).with_field(1);
                at.repetition = Some(place);
                places.push(at);
            }
        }
    }
    places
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
pub(super) fn patients(bundle: &Value) -> Vec<&Value> {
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
