// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The results a run carried into no value: each valued repetition of an
//! OBX-5 is held against what the Bundle holds of it.
//!
//! A row that does not run, a value its type refuses and a resource left out
//! for lack of a required element are each counted where they happen. Any of
//! them can take a result out of the Bundle, so the run looks once at the end
//! and names each result that is gone. No specification governs this: our
//! own design.

use std::collections::BTreeSet;

use fhir_types::codec::Value;

use crate::map::Outcome;
use crate::map::run::{Resource, Run, Write};

/// The field a result's value is in, OBX-5.
const VALUE_FIELD: usize = 5;

/// A write of an OBX-5 that stands: the full url of its resource, the
/// sequence of its OBX and the repetition, both from 1.
pub(super) type Landed = (String, usize, usize);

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
            write.at.repetition.unwrap_or(1),
        )
    })
}

impl Run<'_> {
    /// Counts each valued repetition of an OBX-5 that no kept entry holds.
    pub(super) fn lost(&mut self, landed: &BTreeSet<Landed>, entries: &[(&Resource, Value)]) {
        let kept: BTreeSet<&str> = entries
            .iter()
            .filter(|(resource, document)| {
                resource.type_name != "Observation" || holds_value(document)
            })
            .map(|(resource, _)| resource.full_url.as_str())
            .collect();
        let standing: BTreeSet<(usize, usize)> = landed
            .iter()
            .filter(|(full_url, _, _)| kept.contains(full_url.as_str()))
            .map(|(_, sequence, repetition)| (*sequence, *repetition))
            .collect();
        for (index, segment) in self.parsed.message().segments().iter().enumerate() {
            let Some(field) = segment.field(VALUE_FIELD).filter(|_| segment.id() == "OBX") else {
                continue;
            };
            let at = self.parsed.location(index).with_field(VALUE_FIELD);
            for (repetition, value) in (1_usize..).zip(field.repetitions()) {
                if value.is_valued() && !standing.contains(&(at.sequence, repetition)) {
                    let mut at = at.clone();
                    at.repetition = Some(repetition);
                    self.outcomes.push(Outcome::ValueLost { at });
                }
            }
        }
    }
}

/// Whether an `Observation` holds a value, its own, a component's or an
/// attached one.
fn holds_value(observation: &Value) -> bool {
    let valued = |element: &Value| {
        let Value::Object(members) = element else {
            return false;
        };
        members.keys().any(|name| name.starts_with("value"))
            || members
                .get("extension")
                .and_then(Value::as_array)
                .is_some_and(|extensions| {
                    extensions
                        .iter()
                        .any(|extension| extension.get("valueAttachment").is_some())
                })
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

    use super::holds_value;

    fn observation(text: &str) -> Value {
        serde_json::from_str(text).expect("a JSON document")
    }

    #[test]
    fn an_observation_holds_its_own_a_component_s_or_an_attached_value() {
        for held in [
            r#"{"resourceType":"Observation","valueString":"Reactive"}"#,
            r#"{"resourceType":"Observation","component":[{"valueString":"Reactive"}]}"#,
            r#"{"resourceType":"Observation","extension":[{"url":"u","valueAttachment":{}}]}"#,
        ] {
            assert!(holds_value(&observation(held)), "{held}");
        }
        for empty in [
            r#"{"resourceType":"Observation","status":"final"}"#,
            r#"{"resourceType":"Observation","component":[{"code":{}}]}"#,
            r#"{"resourceType":"Observation","extension":[{"url":"u","valueString":"x"}]}"#,
        ] {
            assert!(!holds_value(&observation(empty)), "{empty}");
        }
    }
}
