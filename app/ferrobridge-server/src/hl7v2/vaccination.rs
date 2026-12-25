// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a message says about a vaccination: one sent before it, and who takes
//! part in one it adds.
//!
//! RXA-21 is the "status of record" and gives "a method of correcting
//! vaccination information transmitted with incorrect patient identifying
//! information" (HL7 v2.5.1 §4.14.7.21, HL7 table 0323): `A` adds one, `U`
//! changes one and `D` deletes one.

use std::collections::BTreeMap;

use ferrobridge_hl7v2::map::amount::is_not_known;
use ferrobridge_hl7v2::parse::{Field, Location, Message};
use fhir_types::codec::Value;

/// The segment of one administration.
const RXA: &str = "RXA";

/// The field of the amount that was given.
const AMOUNT: usize = 6;

/// The field of its unit.
const UNIT: usize = 7;

/// The field of its action code.
const ACTION_CODE: usize = 21;

/// The field of where it was given.
const PLACE: usize = 11;

/// The id of the place inside its vaccination.
const CONTAINED: &str = "place";

/// What a message does to a vaccination that was sent before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// It changes one (`U`).
    Update,
    /// It deletes one (`D`).
    Delete,
}

/// An RXA that changes or deletes a vaccination sent before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Changed {
    /// The place of the segment among the message's RXA segments, from one.
    pub sequence: usize,
    /// What it does.
    pub change: Change,
}

impl Changed {
    /// Returns the segment, its place and the field that says so.
    #[must_use]
    pub const fn at(self) -> (&'static str, usize, usize) {
        (RXA, self.sequence, ACTION_CODE)
    }
}

/// Returns the places of the amounts (RXA-6) that are read as not known where a
/// dose is expected, and of every unit (RXA-7) beside such an amount. The
/// vaccination keeps neither.
///
/// No dose is expected of a vaccination that was not given or that a code of
/// the CDC's own table tells from history, as the `Immunization` of `bundle`
/// says. That guide asks for 999 there, so a message that follows it gets no
/// warning for the amount.
#[must_use]
pub fn unknown_amounts(message: &Message, bundle: &Value) -> Vec<Location> {
    let administrations: Vec<_> = message
        .segments()
        .iter()
        .filter(|segment| segment.id() == RXA)
        .collect();
    let vaccinations: Vec<&Value> = bundle
        .get("entry")
        .and_then(Value::as_array)
        .unwrap_or_default()
        .iter()
        .filter_map(|entry| entry.get("resource"))
        .filter(|resource| {
            resource.get("resourceType").and_then(Value::as_str) == Some("Immunization")
        })
        .collect();
    let paired = vaccinations.len() == administrations.len();
    let mut places = Vec::new();
    for (index, segment) in administrations.into_iter().enumerate() {
        if !segment.text(AMOUNT).is_some_and(is_not_known) {
            continue;
        }
        let vaccination = vaccinations.get(index).filter(|_| paired);
        let at = Location::segment(RXA, index.saturating_add(1));
        if vaccination.is_none_or(|vaccination| expects_a_dose(vaccination)) {
            places.push(at.clone().with_field(AMOUNT));
        }
        if segment.text(UNIT).is_some() {
            places.push(at.with_field(UNIT));
        }
    }
    places
}

/// Returns whether `vaccination` was given, and is not told from history.
fn expects_a_dose(vaccination: &Value) -> bool {
    vaccination.get("status").and_then(Value::as_str) != Some("not-done")
        && vaccination.get("primarySource") != Some(&Value::Bool(false))
}

/// Gives each vaccination of `bundle` the place it was given at, from RXA-11.
///
/// The guide has no row for the field, which later versions replace by RXA-27
/// and RXA-28, and HL7 v2.5.1 §4.14.7.11 calls it the "administered-at
/// location": the ward and the facility (components 1 to 8) and an address (9
/// to 14 of the data type `LA2`). It becomes a contained `Location`. A
/// vaccination the guide gave a place keeps that one, and a message whose
/// vaccinations are not its RXA segments one by one is left as it is. No
/// specification governs this: our own design.
pub fn place(message: &Message, bundle: &mut Value) {
    let places: Vec<Option<Value>> = message
        .segments()
        .iter()
        .filter(|segment| segment.id() == RXA)
        .map(|segment| segment.field(PLACE).and_then(location))
        .collect();
    let Some(Value::Array(entries)) = (match bundle {
        Value::Object(document) => document.get_mut("entry"),
        _ => None,
    }) else {
        return;
    };
    let vaccinations: Vec<&mut BTreeMap<String, Value>> = entries
        .iter_mut()
        .filter_map(|entry| match entry {
            Value::Object(entry) => match entry.get_mut("resource") {
                Some(Value::Object(resource)) => Some(resource),
                _ => None,
            },
            _ => None,
        })
        .filter(|resource| {
            resource.get("resourceType").and_then(Value::as_str) == Some("Immunization")
        })
        .collect();
    if vaccinations.len() != places.len() {
        return;
    }
    for (vaccination, place) in vaccinations.into_iter().zip(places) {
        let Some(place) = place.filter(|_| !vaccination.contains_key("location")) else {
            continue;
        };
        match vaccination.get_mut("contained") {
            Some(Value::Array(contained)) => contained.push(place),
            _ => {
                vaccination.insert(String::from("contained"), Value::Array(vec![place]));
            }
        }
        let reference = Value::String(format!("#{CONTAINED}"));
        vaccination.insert(
            String::from("location"),
            Value::Object(BTreeMap::from([(String::from("reference"), reference)])),
        );
    }
}

/// Returns the `Location` that `field`, an administered-at location, tells of.
fn location(field: &Field) -> Option<Value> {
    let place = field.repetitions().first()?;
    let part = |component| {
        place
            .component(component)
            .and_then(|component| component.subcomponent(1))
            .filter(|text| !text.is_empty())
    };
    let text = |text: &str| Value::String(String::from(text));
    // The facility, the building and its floor, then the ward, the room and the bed.
    let name: Vec<&str> = [4, 7, 8, 1, 2, 3].into_iter().filter_map(part).collect();
    let mut address: BTreeMap<String, Value> = [
        (11, "city"),
        (12, "state"),
        (13, "postalCode"),
        (14, "country"),
    ]
    .into_iter()
    .filter_map(|(component, name)| Some((String::from(name), text(part(component)?))))
    .collect();
    let lines: Vec<Value> = [9, 10].into_iter().filter_map(part).map(text).collect();
    if !lines.is_empty() {
        address.insert(String::from("line"), Value::Array(lines));
    }
    if name.is_empty() && address.is_empty() {
        return None;
    }
    let mut location = BTreeMap::from([
        (String::from("resourceType"), text("Location")),
        (String::from("id"), text(CONTAINED)),
    ]);
    if !name.is_empty() {
        location.insert(String::from("name"), Value::String(name.join(", ")));
    }
    if !address.is_empty() {
        location.insert(String::from("address"), Value::Object(address));
    }
    Some(Value::Object(location))
}

/// Returns the first RXA of `message` that changes or deletes a vaccination
/// sent before.
#[must_use]
pub fn changed(message: &Message) -> Option<Changed> {
    let administrations = message
        .segments()
        .iter()
        .filter(|segment| segment.id() == RXA);
    (1_usize..)
        .zip(administrations)
        .find_map(|(sequence, segment)| {
            let action = segment
                .field(ACTION_CODE)?
                .repetitions()
                .first()?
                .component(1)?
                .subcomponent(1)?;
            let change = match action {
                "U" => Change::Update,
                "D" => Change::Delete,
                _ => return None,
            };
            Some(Changed { sequence, change })
        })
}

/// Names the maker of each vaccination of `bundle` and who takes part in it
/// where the vaccination refers to them.
///
/// The guide builds a `Practitioner` of RXA-10 and an `Organization` of RXA-17
/// and refers to each by its place in the Bundle. A composition holds no
/// reference to an entry of a message that is gone, so the reference carries
/// the name and the identifier instead, the logical reference of FHIR R4
/// (<https://hl7.org/fhir/R4/references.html#logical>). A party with neither
/// is left as it is. No specification governs this: our own design.
pub fn name_parties(bundle: &mut Value) {
    let Some(Value::Array(entries)) = (match bundle {
        Value::Object(document) => document.get_mut("entry"),
        _ => None,
    }) else {
        return;
    };
    let parties: BTreeMap<String, Value> = entries.iter().filter_map(party).collect();
    for entry in entries {
        let Value::Object(entry) = entry else {
            continue;
        };
        let Some(Value::Object(vaccination)) = entry.get_mut("resource") else {
            continue;
        };
        if vaccination.get("resourceType").and_then(Value::as_str) != Some("Immunization") {
            continue;
        }
        if let Some(maker) = vaccination.get_mut("manufacturer") {
            name(maker, &parties);
        }
        if let Some(Value::Array(performers)) = vaccination.get_mut("performer") {
            for performer in performers {
                if let Value::Object(performer) = performer
                    && let Some(actor) = performer.get_mut("actor")
                {
                    name(actor, &parties);
                }
            }
        }
    }
}

/// Puts the logical reference of the party `reference` refers to in its place.
fn name(reference: &mut Value, parties: &BTreeMap<String, Value>) {
    if let Some(named) = reference
        .get("reference")
        .and_then(Value::as_str)
        .and_then(|literal| parties.get(literal))
    {
        *reference = named.clone();
    }
}

/// Returns the `fullUrl` of `entry` and the logical reference to it, when it
/// is a person or an organisation with a name or a number.
fn party(entry: &Value) -> Option<(String, Value)> {
    let resource = entry.get("resource")?;
    let name = match resource.get("resourceType")?.as_str()? {
        "Practitioner" => person_name(resource),
        "Organization" => resource
            .get("name")
            .and_then(Value::as_str)
            .map(str::to_owned),
        _ => return None,
    };
    let identifier = resource
        .get("identifier")
        .and_then(Value::as_array)
        .and_then(<[Value]>::first);
    let number = identifier.and_then(|identifier| identifier.get("value"));
    let display = name.or_else(|| number.and_then(Value::as_str).map(str::to_owned))?;
    let mut reference = BTreeMap::from([(String::from("display"), Value::String(display))]);
    if let Some(identifier) = identifier.filter(|_| number.is_some()) {
        reference.insert(String::from("identifier"), identifier.clone());
    }
    let url = entry.get("fullUrl")?.as_str()?.to_owned();
    Some((url, Value::Object(reference)))
}

/// Returns the given and family names of the first name of `practitioner`.
fn person_name(practitioner: &Value) -> Option<String> {
    let name = practitioner.get("name")?.as_array()?.first()?;
    let given = name
        .get("given")
        .and_then(Value::as_array)
        .unwrap_or_default();
    let parts: Vec<&str> = given
        .iter()
        .chain(name.get("family"))
        .filter_map(Value::as_str)
        .collect();
    (!parts.is_empty()).then(|| parts.join(" "))
}

#[cfg(test)]
mod tests {
    use fhir_types::codec::Value;

    use super::name_parties;

    /// The Bundle of one vaccination given by a nurse, with a vaccine of
    /// `maker`.
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn bundle(maker: &serde_json::Value) -> Value {
        Value::from_serde_json(serde_json::json!({
            "resourceType": "Bundle",
            "entry": [
                { "fullUrl": "urn:uuid:v", "resource": { "resourceType": "Immunization",
                    "manufacturer": { "reference": "urn:uuid:m" },
                    "performer": [{ "actor": { "reference": "urn:uuid:n" } },
                        { "actor": { "reference": "urn:uuid:r" } }] } },
                { "fullUrl": "urn:uuid:n", "resource": { "resourceType": "Practitioner",
                    "identifier": [{ "system": "urn:oid:2.999.8", "value": "N-1" }],
                    "name": [{ "given": ["Dana"], "family": "Synthetic" }] } },
                { "fullUrl": "urn:uuid:r", "resource": { "resourceType": "PractitionerRole" } },
                { "fullUrl": "urn:uuid:m", "resource": maker }
            ]
        }))
    }

    /// The vaccination of `bundle`.
    fn vaccination(bundle: &Value) -> &Value {
        bundle
            .get("entry")
            .and_then(Value::as_array)
            .and_then(<[Value]>::first)
            .and_then(|entry| entry.get("resource"))
            .expect("the vaccination")
    }

    /// The text at `key` of `value`.
    fn text<'v>(value: Option<&'v Value>, key: &str) -> Option<&'v str> {
        value?.get(key)?.as_str()
    }

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn who_gave_it_and_who_made_it_are_named_where_they_are_referred_to() {
        for (maker, named) in [
            (
                serde_json::json!({ "resourceType": "Organization", "name": "Synthetic Vaccines",
                    "identifier": [{ "value": "SYN" }] }),
                "Synthetic Vaccines",
            ),
            (
                serde_json::json!({ "resourceType": "Organization",
                    "identifier": [{ "value": "SYN" }] }),
                "SYN",
            ),
        ] {
            let mut bundle = bundle(&maker);
            name_parties(&mut bundle);
            let vaccination = vaccination(&bundle);
            assert_eq!(
                Some(named),
                text(vaccination.get("manufacturer"), "display")
            );
            let performers = vaccination
                .get("performer")
                .and_then(Value::as_array)
                .expect("the performers");
            let actor = performers.first().and_then(|first| first.get("actor"));
            assert_eq!(Some("Dana Synthetic"), text(actor, "display"));
            assert_eq!(None, text(actor, "reference"));
            assert_eq!(
                Some("N-1"),
                text(actor.and_then(|actor| actor.get("identifier")), "value")
            );
            let role = performers.last().and_then(|last| last.get("actor"));
            assert_eq!(
                Some("urn:uuid:r"),
                text(role, "reference"),
                "a role has no name of its own"
            );
        }
    }
}
