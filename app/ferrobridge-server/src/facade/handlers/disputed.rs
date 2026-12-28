// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A result in dispute that is read without its report.
//!
//! The report says of which test the laboratory sent something else
//! ([`crate::hl7v2::correction::signed`]), and a client that reads or finds the `Observation`
//! alone does not see the report. The composition the result is read from holds both, so the
//! `Observation` gets the same words as a note. Its status stays what the laboratory verified.
// NOTE: FHIR R4 `Observation.note`: "May include general statements about the observation, or
// statements about significant, unexpected or unreliable results values".

use std::collections::BTreeSet;

use fhir_types::codec::{Object, Value};

use super::narrative::concept;
use crate::hl7v2::correction::sentence::is_about;

/// Adds to `body`, when it is an `Observation`, each of `sentences`, those its report shows,
/// that is about its test.
pub(crate) fn note(body: &mut Object, sentences: &BTreeSet<String>) {
    if sentences.is_empty()
        || body.get("resourceType").and_then(Value::as_str) != Some("Observation")
    {
        return;
    }
    let test = body.get("code").and_then(concept).unwrap_or_default();
    let own = sentences.iter().filter(|sentence| is_about(sentence, test));
    let own = own.map(|sentence| {
        let member = (String::from("text"), Value::String(sentence.clone()));
        Value::Object(std::iter::once(member).collect())
    });
    let own: Vec<Value> = own.collect();
    if own.is_empty() {
        return;
    }
    let mut notes = match body.get("note") {
        Some(Value::Array(notes)) => notes.clone(),
        _ => Vec::new(),
    };
    notes.extend(own);
    body.insert(String::from("note"), Value::Array(notes));
}
