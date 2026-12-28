// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The coded values (OBX-5) and the specimen types (SPM-4) a message gives by a code of its
//! sender alone: one without a coding system, or with `L`.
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

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use ferrobridge_hl7v2::map::carried::Carried;
use ferrobridge_hl7v2::parse::{Field, Location, Message, Segment};
use fhir_types::codec::Value;

use crate::hl7v2::correction::answer::Aside;
use crate::hl7v2::edit::{entries_of, resource_of};
use crate::hl7v2::local_codes::{LOCAL, LOCAL_CODES, complete, own_code};
use crate::hl7v2::origin;
use crate::hl7v2::said::component;

/// The value of a result, in OBX and in the `Observation`.
const VALUE: (usize, &str) = (5, "valueCodeableConcept");

/// The type of a specimen, in SPM.
const TYPE: usize = 4;

/// The types of a coded value (OBX-2).
const CODED: [&str; 4] = ["CE", "CF", "CNE", "CWE"];

/// What the sender is told of a value whose code names no coding system.
const WITHOUT_SYSTEM: &str = "this value has a code and names no coding system, so the code is stored as one of this sender's own beside its name, and nothing is read from it. Name the coding system behind the name of the code, or let the receiving site name the one of this sender's tests (`test_code_system`)";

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
        let url = url.map_or_default(str::to_owned);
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

/// Returns each SPM of `message` with its place among them, from one.
fn specimens(message: &Message) -> impl Iterator<Item = (usize, &Segment)> {
    let specimens = message.segments().iter().filter(|one| one.id() == "SPM");
    (1_usize..).zip(specimens)
}

/// Returns each specimen type of `message` that has a code and names no coding system.
fn types(message: &Message) -> Vec<Type<'_>> {
    let mut found = Vec::new();
    for (sequence, specimen) in specimens(message) {
        let part = |position| component(specimen, TYPE, position);
        if let (Some(code), None) = (part(1), part(3)) {
            found.push(Type {
                at: Location::segment("SPM", sequence).with_field(TYPE),
                code,
                name: part(2),
            });
        }
    }
    found
}

/// Returns the codes `message` gives a specimen type as local ones ([`LOCAL`]).
pub(super) fn local_types(message: &Message) -> BTreeSet<String> {
    let codes = specimens(message).filter_map(|(_, specimen)| {
        let part = |position| component(specimen, TYPE, position);
        part(1).filter(|_| part(3) == Some(LOCAL))
    });
    codes.map(str::to_owned).collect()
}

/// Returns the specimen type `kind` as it was before [`name`] gave a code of it the system of
/// the sender: with [`LOCAL`] when the code is one of `local`, and without the code when it
/// named no system.
pub(super) fn as_sent<'v>(kind: &'v Value, local: &BTreeSet<String>) -> Cow<'v, Value> {
    let is_own = |coding: &Value| {
        let system = coding.get("system").and_then(Value::as_str);
        system.is_some_and(|system| system.starts_with(LOCAL_CODES))
    };
    let codings = kind.get("coding").and_then(Value::as_array);
    let codings = codings.unwrap_or_default();
    let Value::Object(members) = kind else {
        return Cow::Borrowed(kind);
    };
    if !codings.iter().any(is_own) {
        return Cow::Borrowed(kind);
    }
    let mut sent = Vec::new();
    for coding in codings {
        let mut coding = coding.clone();
        if is_own(&coding) {
            let code = coding.get("code").and_then(Value::as_str);
            if !code.is_some_and(|code| local.contains(code)) {
                continue;
            }
            if let Value::Object(coding) = &mut coding {
                coding.insert(String::from("system"), Value::String(LOCAL.to_owned()));
            }
        }
        sent.push(coding);
    }
    let mut members = members.clone();
    if sent.is_empty() {
        members.remove("coding");
    } else {
        members.insert(String::from("coding"), Value::Array(sent));
    }
    Cow::Owned(Value::Object(members))
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;
    use std::sync::Arc;

    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::map::carried::Carried;
    use ferrobridge_hl7v2::parse::lex::lex;
    use fhir_types::codec::Value;

    use super::{as_sent, local_types, name};

    /// The type in a Bundle of one specimen.
    fn type_of(bundle: &Value) -> &Value {
        let entry = bundle.get("entry").and_then(Value::as_array);
        let entry = entry.and_then(<[Value]>::first).expect("an entry");
        let specimen = entry.get("resource").expect("a specimen");
        specimen.get("type").expect("a type")
    }

    // A report of an earlier release is known by what its specimen said then, so a type that
    // reads as another one would store the report a second time.
    #[test]
    fn a_specimen_type_is_told_apart_by_what_was_sent() {
        let system = "https://ferrobridge.eu/fhir/CodeSystem/hl7v2-local/LAB/NORTHLAB";
        let named = format!(
            r#"{{"coding":[{{"code":"WANG","display":"Slijmvlies","system":"{system}"}}],"text":"Slijmvlies"}}"#
        );
        let bare = format!(r#"{{"coding":[{{"code":"WANG","system":"{system}"}}],"text":"WANG"}}"#);
        let snomed = r#"{"coding":[{"code":"119297000","system":"http://snomed.info/sct"}]}"#;
        for (sent, mapped, stored) in [
            ("WANG^Slijmvlies", r#"{"text":"Slijmvlies"}"#, &*named),
            ("WANG", r#"{"text":"WANG"}"#, &*bare),
            (
                "WANG^Slijmvlies^L",
                r#"{"coding":[{"code":"WANG","display":"Slijmvlies","system":"L"}],"text":"Slijmvlies"}"#,
                &*named,
            ),
            ("119297000^^SCT", snomed, snomed),
        ] {
            let text = format!("MSH|^~\\&|LAB|NORTHLAB\rSPM|1|SPC-1||{sent}\r");
            let message = lex(&text, Charset::Ascii).expect("it lexes").message;
            let carried = Carried {
                segment: Cow::Borrowed("SPM"),
                sequence: 1,
                field: 4,
                full_url: Arc::from("urn:s"),
                path: String::from("Specimen.type.text"),
            };
            let bundle = format!(
                r#"{{"entry":[{{"fullUrl":"urn:s","resource":{{"resourceType":"Specimen","type":{mapped}}}}}]}}"#
            );
            let mut bundle: Value = serde_json::from_str(&bundle).expect("JSON");
            name(&mut bundle, (&message, &[carried]), system);
            let json = |text: &str| serde_json::from_str::<Value>(text).expect("JSON");
            assert_eq!(&json(stored), type_of(&bundle), "{sent}");
            let read = as_sent(type_of(&bundle), &local_types(&message));
            assert_eq!(json(mapped), *read, "{sent}");
        }
    }
}
