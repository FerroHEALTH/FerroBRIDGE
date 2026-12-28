// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The results a run carried into no value: each valued repetition of an
//! OBX-5 is held against what the Bundle holds of it.
//!
//! A row that does not run, a value its type refuses and a resource left out
//! for lack of a required element are each counted where they happen. Any of
//! them can take a result out of the Bundle, so the run looks once at the end
//! and names each result that is gone, and each text that is there in part.
//! No specification governs this: our own design.

use std::collections::{BTreeMap, BTreeSet};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use fhir_types::codec::Value;

use crate::map::Outcome;
use crate::map::encapsulated::FILE_OF_RESULT;
use crate::map::run::text::{holds_all, is_lined};
use crate::map::run::{Resource, Run, Write};
use crate::parse::Field;

/// The field a result's value is in, OBX-5.
const VALUE_FIELD: usize = 5;

/// The field a result's unit is in, OBX-6.
const UNIT_FIELD: usize = 6;

/// A write of an OBX-5 or an OBX-6 that stands: the full url of its resource,
/// the sequence of its OBX, the field and the repetition, all from 1, or no
/// repetition for a write that carries every one.
pub(super) type Landed = (String, usize, usize, Option<usize>);

/// Returns what `write` carried of a result into `resource`, `None` for a
/// write of anything else.
///
/// A row that names an extension's url writes a literal of the guide, which
/// carries nothing of the value.
pub(super) fn landed(resource: &Resource, write: &Write) -> Option<Landed> {
    let field = write
        .at
        .field
        .filter(|field| write.at.segment == "OBX" && [VALUE_FIELD, UNIT_FIELD].contains(field))?;
    let names_extension = write.row.target.rsplit('.').next() == Some("url");
    (!names_extension).then(|| {
        (
            resource.full_url.clone(),
            write.at.sequence,
            field,
            write.at.repetition,
        )
    })
}

impl Run<'_> {
    /// Counts each valued repetition of an OBX-5 that no kept entry holds, or
    /// holds a text of without all its words, and each unit nothing holds.
    pub(super) fn lost(&mut self, landed: &BTreeSet<Landed>, entries: &[(&Resource, Value)]) {
        let kept: BTreeMap<&str, Option<String>> = entries
            .iter()
            .filter(|(resource, document)| {
                resource.type_name != "Observation" || holds_value(document)
            })
            .map(|(resource, document)| {
                let text = match resource.type_name.as_str() {
                    "DocumentReference" => text_of_parts(document),
                    _ => text_of(document),
                };
                (resource.full_url.as_str(), text)
            })
            .collect();
        for (index, segment) in self.parsed.message().segments().iter().enumerate() {
            let Some(field) = segment.field(VALUE_FIELD).filter(|_| segment.id() == "OBX") else {
                continue;
            };
            let kind = segment.text(2).unwrap_or_default();
            let escape = self.parsed.message().delimiters().escape;
            let at = self.parsed.location(index).with_field(VALUE_FIELD);
            for (repetition, value) in (1_usize..).zip(field.repetitions()) {
                let stands = landed
                    .iter()
                    .filter(|(_, sequence, field, carried)| {
                        (*sequence, *field) == (at.sequence, VALUE_FIELD)
                            && carried.is_none_or(|one| one == repetition)
                    })
                    .filter_map(|(full_url, _, _, _)| kept.get(full_url.as_str()))
                    .any(|text| {
                        text.as_deref()
                            .is_none_or(|text| holds_all(kind, value, escape, text))
                    });
                if value.is_valued() && !stands {
                    let mut at = at.clone();
                    at.repetition = Some(repetition);
                    self.outcomes.push(Outcome::ValueLost { at });
                }
            }
            // A text holds its unit itself ([`Run::text`]), and any other value of a type the guide
            // reads no unit for, such as a code, leaves it.
            let unit = self.parsed.location(index).with_field(UNIT_FIELD);
            let has_unit = is_lined(kind)
                || kind == "ST"
                || landed.iter().any(|(_, sequence, field, _)| {
                    (*sequence, *field) == (unit.sequence, UNIT_FIELD)
                });
            if segment.field(UNIT_FIELD).is_some_and(Field::is_valued) && !has_unit {
                self.outcomes.push(Outcome::UnmappedField { at: unit });
            }
        }
    }
}

/// Returns the text an `Observation` holds as its value or its components',
/// `None` for one that holds none.
fn text_of(observation: &Value) -> Option<String> {
    let components = observation.get("component").and_then(Value::as_array);
    let texts: Vec<&str> = core::iter::once(observation)
        .chain(components.unwrap_or_default())
        .filter_map(|element| element.get("valueString")?.as_str())
        .collect();
    (!texts.is_empty()).then(|| texts.join("\n"))
}

/// Returns the plain text the parts of a `DocumentReference` hold, `None` for
/// one that holds files alone.
fn text_of_parts(document: &Value) -> Option<String> {
    let parts = document.get("content").and_then(Value::as_array);
    let texts: Vec<String> = parts
        .unwrap_or_default()
        .iter()
        .filter_map(|part| part.get("attachment"))
        .filter(|part| part.get("contentType").and_then(Value::as_str) == Some("text/plain"))
        .filter_map(|part| STANDARD.decode(part.get("data")?.as_str()?).ok())
        .map(|text| String::from_utf8_lossy(&text).into_owned())
        .collect();
    (!texts.is_empty()).then(|| texts.join("\n"))
}

/// Whether an `Observation` holds a value, its own or a component's.
///
/// The file of an `ED` is one, in the extension [`FILE_OF_RESULT`] with its bytes. The guide writes
/// the reference of an `RP` into an extension of its own, whose bytes the message does not
/// have, so that is none.
fn holds_value(observation: &Value) -> bool {
    let valued = |element: &Value| {
        matches!(element, Value::Object(members)
            if members.keys().any(|name| name.starts_with("value")))
    };
    let holds_file = |extension: &Value| {
        let url = extension.get("url").and_then(Value::as_str);
        let data = || extension.get("valueAttachment")?.get("data")?.as_str();
        url == Some(FILE_OF_RESULT) && data().is_some_and(|data| !data.is_empty())
    };
    let extensions = observation.get("extension").and_then(Value::as_array);
    valued(observation)
        || extensions.is_some_and(|extensions| extensions.iter().any(holds_file))
        || observation
            .get("component")
            .and_then(Value::as_array)
            .is_some_and(|components| components.iter().any(valued))
}

#[cfg(test)]
mod tests {
    use fhir_types::codec::Value;

    use super::{holds_value, text_of_parts};

    fn observation(text: &str) -> Value {
        serde_json::from_str(text).expect("a JSON document")
    }

    #[test]
    fn a_document_holds_the_text_of_its_plain_parts() {
        // "Seen today." and `%PDF`, in base64.
        let text = r#"{"attachment":{"contentType":"text/plain","data":"U2VlbiB0b2RheS4="}}"#;
        let file = r#"{"attachment":{"contentType":"application/pdf","data":"JVBERg=="}}"#;
        for (parts, held) in [
            (format!("{file},{text}"), Some("Seen today.")),
            (file.to_owned(), None),
        ] {
            let document = observation(&format!(r#"{{"content":[{parts}]}}"#));
            assert_eq!(held, text_of_parts(&document).as_deref());
        }
    }

    #[test]
    fn an_observation_holds_its_own_or_a_component_s_value() {
        for held in [
            r#"{"resourceType":"Observation","valueString":"Reactive"}"#,
            r#"{"resourceType":"Observation","component":[{"valueString":"Reactive"}]}"#,
            r#"{"resourceType":"Observation","extension":[{"url":"http://hl7.org/fhir/5.0/StructureDefinition/extension-Observation.value","valueAttachment":{"data":"JVBERg=="}}]}"#,
        ] {
            assert!(holds_value(&observation(held)), "{held}");
        }
        for empty in [
            r#"{"resourceType":"Observation","status":"final"}"#,
            r#"{"resourceType":"Observation","component":[{"code":{}}]}"#,
            r#"{"resourceType":"Observation","extension":[{"url":"u","valueAttachment":{}}]}"#,
        ] {
            assert!(!holds_value(&observation(empty)), "{empty}");
        }
    }
}
