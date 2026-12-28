// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The coded values (OBX-5) and the specimen types (SPM-4, OBR-15) a message gives by a
//! code of its sender alone: one without a coding system, or with `L`.
//!
//! Each is kept as it was sent, its name as the text and its code under the coding system
//! of the sender, as a test is ([`crate::hl7v2::local_codes`]). Such a value can decide
//! something, a susceptibility or a blood group, so nothing is read from its code: no map
//! translates it, and the coding system a site names for its tests is not taken for it. A
//! specimen type that HL7 table 0487 has is translated by the guide's maps before.
//!
//! No specification says what a receiver does with such a code: our own design.
// NOTE: HL7 v2.5.1 §2.A.1.6: a coding system that is absent "will be taken to mean the
// locally-defined system".

use std::collections::BTreeMap;

use ferrobridge_hl7v2::map::carried::Carried;
use ferrobridge_hl7v2::parse::{Component, Field, Location, Message, Repetition};
use fhir_types::codec::Value;

use crate::hl7v2::correction::answer::Aside;
use crate::hl7v2::edit::{entries_of, resource_of};
use crate::hl7v2::local_codes::{complete, own_code};
use crate::hl7v2::origin;

/// The value of a result, in OBX and in the `Observation`.
const VALUE: (usize, &str) = (5, "valueCodeableConcept");

/// The types of a coded value (OBX-2).
const CODED: [&str; 4] = ["CE", "CF", "CNE", "CWE"];

/// What the sender is told of a value whose code names no coding system.
const WITHOUT_SYSTEM: &str = "this value has a code and names no coding system, so the code is stored as one of this sender's own beside its name, and nothing is read from it. Name the coding system behind the name of the code";

/// The type of a specimen as the message has it.
struct Type<'m> {
    /// Where it stands.
    at: Location,
    /// Its code.
    code: &'m str,
    /// Its name.
    name: Option<&'m str>,
}

/// Gives each coded value and specimen type of `bundle` that has a code of the sender alone
/// its `system`. The maps wrote the bundle of `message`, and `carried` says where each
/// field went. Returns what the sender is told of those that name no coding system.
pub(super) fn name(
    bundle: &mut Value,
    (message, carried): (&Message, &[Carried]),
    system: &str,
) -> Option<Aside> {
    let types = types(message);
    let mut places = values(message);
    for entry in entries_of(bundle).into_iter().flatten() {
        let url = entry.get("fullUrl").and_then(Value::as_str);
        let url = url.map(str::to_owned).unwrap_or_default();
        let Some(resource) = resource_of(entry) else {
            continue;
        };
        match resource.get("resourceType").and_then(Value::as_str) {
            Some("Observation") => {
                of_the_sender(resource, system);
                if let Some(Value::Array(components)) = resource.get_mut("component") {
                    for component in components {
                        if let Value::Object(component) = component {
                            of_the_sender(component, system);
                        }
                    }
                }
            }
            Some("Specimen") => {
                let Some(Value::Object(kind)) = resource.get_mut("type") else {
                    continue;
                };
                let is_from = |one: &&Type<'_>| {
                    carried.iter().any(|carried| {
                        *carried.full_url == *url
                            && carried.segment == one.at.segment
                            && carried.sequence == one.at.sequence
                            && Some(carried.field) == one.at.field
                            && carried.path.starts_with("Specimen.type")
                    })
                };
                // A type the maps translated has a coding.
                let sent = types.iter().find(is_from);
                if let Some(sent) = sent.filter(|_| !kind.contains_key("coding")) {
                    let members = [("code", Some(sent.code)), ("display", sent.name)];
                    let members = members.into_iter().filter_map(|(name, text)| {
                        Some((name.to_owned(), Value::String(text?.to_owned())))
                    });
                    let coding = Value::Object(members.collect());
                    kind.insert(String::from("coding"), Value::Array(vec![coding]));
                    if !places.contains(&sent.at) {
                        places.push(sent.at.clone());
                    }
                }
                complete(kind, system, &BTreeMap::new());
            }
            _ => {}
        }
    }
    (!places.is_empty()).then_some((places, WITHOUT_SYSTEM))
}

/// Gives the coded value of `holder`, a result or one of its several values, `system`.
fn of_the_sender(holder: &mut BTreeMap<String, Value>, system: &str) {
    if let Some(Value::Object(value)) = holder.get_mut(VALUE.1) {
        complete(value, system, &BTreeMap::new());
    }
}

/// Returns the place of each coded value of `message` that is stored and has a code that
/// names no coding system.
fn values(message: &Message) -> Vec<Location> {
    let results = message.segments().iter().filter(|one| one.id() == "OBX");
    (1_usize..)
        .zip(results)
        .filter(|(_, result)| result.text(2).is_some_and(|kind| CODED.contains(&kind)))
        .filter(|(_, result)| {
            let values = result.field(VALUE.0).map_or_default(Field::repetitions);
            values.iter().any(|value| {
                let part = |position| value.component(position)?.subcomponent(1);
                own_code(part).is_some_and(|(_, is_local)| !is_local)
            })
        })
        .map(|(sequence, _)| Location::segment("OBX", sequence).with_field(VALUE.0))
        .filter(|at| !origin::is_withdrawn(message, at))
        .collect()
}

/// Returns each specimen type of `message` that has a code and names no coding system.
fn types(message: &Message) -> Vec<Type<'_>> {
    let mut found = Vec::new();
    for (id, field) in [("SPM", 4), ("OBR", 15)] {
        let segments = message.segments().iter().filter(|one| one.id() == id);
        for (sequence, segment) in (1_usize..).zip(segments) {
            let value = segment.field(field).map_or_default(Field::repetitions);
            let value: Option<&Repetition> = value.first();
            // NOTE: HL7 v2.5.1 §2.A.68: the type of a specimen source (OBR-15) is its first component, a
            // CWE whose parts are subcomponents there.
            let source: Option<&Component> = value.and_then(|value| value.component(1));
            let part = |position| {
                if id == "OBR" {
                    source?.subcomponent(position)
                } else {
                    value?.component(position)?.subcomponent(1)
                }
            };
            if let (Some(code), None) = (part(1), part(3)) {
                found.push(Type {
                    at: Location::segment(id, sequence).with_field(field),
                    code,
                    name: part(2),
                });
            }
        }
    }
    found
}
