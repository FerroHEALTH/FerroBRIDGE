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
use crate::map::run::text::holds_all;
use crate::map::run::{Resource, Run, Write};

/// The field a result's value is in, OBX-5.
const VALUE_FIELD: usize = 5;

/// A write of an OBX-5 that stands: the full url of its resource, the
/// sequence of its OBX and the repetition, both from 1, or no repetition for
/// a write that carries every one.
pub(super) type Landed = (String, usize, Option<usize>);

/// Returns what `write` carried of an OBX-5 into `resource`, `None` for a
/// write of anything else.
///
/// A row that names an extension's url writes a literal of the guide, which
/// carries nothing of the value.
pub(super) fn landed(resource: &Resource, write: &Write) -> Option<Landed> {
    let of_value = write.at.segment == "OBX" && write.at.field == Some(VALUE_FIELD);
    let names_extension = write.row.target.rsplit('.').next() == Some("url");
    (of_value && !names_extension).then(|| {
        (
            resource.full_url.clone(),
            write.at.sequence,
            write.at.repetition,
        )
    })
}

impl Run<'_> {
    /// Counts each valued repetition of an OBX-5 that no kept entry holds, or
    /// holds a text of without all its words.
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
                    .filter(|(_, sequence, carried)| {
                        *sequence == at.sequence && carried.is_none_or(|one| one == repetition)
                    })
                    .filter_map(|(full_url, _, _)| kept.get(full_url.as_str()))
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
/// The guide writes a document of an OBX-5 (`ED`, `RP`) into an extension of
/// FHIR R5. An R4 reader may ignore an extension it does not know
/// (<https://hl7.org/fhir/R4/extensibility.html>) and then sees a result
/// without a value, so an attachment there is no value (#3072).
fn holds_value(observation: &Value) -> bool {
    let valued = |element: &Value| {
        matches!(element, Value::Object(members)
            if members.keys().any(|name| name.starts_with("value")))
    };
    valued(observation)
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
