// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The function that keeps the words of every dose step in one openEHR text.
//!
//! `openEHR-EHR-INSTRUCTION.medication_order.v3` has one text for the whole,
//! `at0009`, "Complete narrative description about how the ordered item is to be
//! used", and R4 has an entry of `dosage` for each step. The order of the steps
//! is `Dosage.sequence`: "If the sequence number of multiple Dosages is the same,
//! then it is implied that the instructions are to be treated as concurrent. If
//! the sequence number is different, then the Dosages are intended to be
//! sequential" (<https://hl7.org/fhir/R4/dosage-definitions.html>). The steps stand in that
//! order, a line each; steps that name no number at all stand as they were sent.
//! A text cannot say that two steps run at once, so those are refused, and so
//! are steps of which some name a number and some do not, steps by different
//! routes, and a step that says nothing beside others. A step with no text is
//! said in words from its structure. No specification defines the function: our own design.

use fhir_types::codec::Value;

use crate::engine::library::directions::overall;
use crate::engine::library::joined;
use crate::engine::library::refused;
use crate::engine::traverse::functions::MappingCodeError;
use crate::engine::traverse::functions::Ports;

/// The name of the function.
pub const DOSAGE_TEXTS: &str = "dosageTexts";

/// The members of a `Dosage` the function reads.
pub const READS: &[&str] = &[TEXT, SEQUENCE];

/// The words of a step.
const TEXT: &str = "text";

/// The route of a step.
const ROUTE: &str = "route";

/// The number of a step.
const SEQUENCE: &str = "sequence";

/// Writes the words of the steps `element` lists as one `DV_TEXT`.
///
/// # Errors
///
/// Returns [`MappingCodeError::Refused`] when the order of several steps cannot
/// be kept, or one of several has no words.
pub fn to_openehr(element: &Value) -> Result<Ports, MappingCodeError> {
    let steps = element.as_array().unwrap_or_default();
    if let [only] = steps {
        return said(only)?
            .as_ref()
            .map_or_else(|| Ok(Ports::new()), joined::to_openehr);
    }
    if steps
        .iter()
        .any(|step| step.get(ROUTE) != steps.first().and_then(|first| first.get(ROUTE)))
    {
        return Err(refused(
            DOSAGE_TEXTS,
            "the dose steps differ in their route, and the order holds the route for all of them, \
             so the record could not say which belongs to which",
        ));
    }
    let mut numbered: Vec<(Option<u64>, Value)> = Vec::with_capacity(steps.len());
    for step in steps {
        let text = said(step)?.ok_or_else(|| {
            refused(
                DOSAGE_TEXTS,
                "a dose step that says nothing stands beside others, and the one text of the order \
                 would not name it",
            )
        })?;
        numbered.push((number(step)?, text));
    }
    let named = numbered.iter().filter(|(at, _)| at.is_some()).count();
    if named > 0 && named < numbered.len() {
        return Err(refused(
            DOSAGE_TEXTS,
            "some dose steps have a sequence number and some have none, so their order is not known",
        ));
    }
    numbered.sort_by_key(|&(at, _)| at);
    let mut before = None;
    for &(at, _) in &numbered {
        if at.is_some() && at == before {
            return Err(refused(
                DOSAGE_TEXTS,
                "two dose steps have the same sequence number, so they are taken at the same time, \
                 which the one text of the order cannot say",
            ));
        }
        before = at;
    }
    let texts = numbered.into_iter().map(|(_, text)| text).collect();
    joined::to_openehr(&Value::Array(texts))
}

/// Returns the words of `step`: its text, or what its structure says when it
/// has none, so a dose sent without a text is not lost.
fn said(step: &Value) -> Result<Option<Value>, MappingCodeError> {
    if let Some(text) = step.get(TEXT) {
        return Ok(Some(text.clone()));
    }
    Ok(overall::in_words(DOSAGE_TEXTS, step)?.map(Value::String))
}

/// Returns the sequence number of `step`, `None` when it names none.
fn number(step: &Value) -> Result<Option<u64>, MappingCodeError> {
    step.get(SEQUENCE)
        .map(|number| match *number {
            Value::Number(ref number) => number.as_str().parse().map_err(|_refused| {
                refused(DOSAGE_TEXTS, "a sequence number is no whole number from 0")
            }),
            _ => Err(refused(DOSAGE_TEXTS, "a sequence is no number")),
        })
        .transpose()
}

/// Reads the text back as one step.
///
/// # Errors
///
/// The errors of [`joined::to_fhir`].
pub fn to_fhir(ports: &Ports) -> Result<Option<Value>, MappingCodeError> {
    let Some(Value::Array(texts)) = joined::to_fhir(ports)? else {
        return Ok(None);
    };
    let steps = texts.into_iter().map(|text| {
        let mut step = fhir_types::codec::Object::default();
        step.insert(String::from(TEXT), text);
        Value::Object(step)
    });
    Ok(Some(Value::Array(steps.collect())))
}
