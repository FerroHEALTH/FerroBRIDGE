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
//! Where lines alone would not say the order (two steps with one number, or some
//! with a number and some without), each line names its step. The order holds one
//! route for all its steps, so steps by different routes name theirs in their
//! line, and the record holds no route in structure. What a step says in structure
//! stands after its text. No specification defines the function: our own design.

use fhir_types::codec::Value;

use crate::engine::library::directions::overall;
use crate::engine::library::directions::overall::Route;
use crate::engine::library::joined;
use crate::engine::library::refused;
use crate::engine::traverse::functions::MappingCodeError;
use crate::engine::traverse::functions::Ports;

/// The name of the function.
pub const DOSAGE_TEXTS: &str = "dosageTexts";

/// The routes of the order, beside its narrative.
const ROUTES: &str = "../items[at0091]";

/// The ports of the function: the narrative the mapping names, and the routes.
pub const PORTS: &[&str] = &["", ROUTES];

/// The ports the function writes one value per instance at.
pub const REPEATING_PORTS: &[&str] = &[ROUTES];

/// The members of a `Dosage` the function keeps. A modifier extension and any
/// other extension are none of them.
pub const READS: &[&str] = &[
    TEXT,
    SEQUENCE,
    "additionalInstruction",
    "patientInstruction",
    "timing.code",
    "timing.event",
    "timing.repeat",
    "asNeeded",
    "site",
    ROUTE,
    "method",
    "doseAndRate",
    "maxDosePerPeriod",
    "maxDosePerAdministration",
    "maxDosePerLifetime",
];

/// The words of a step.
const TEXT: &str = "text";

/// The route of a step.
const ROUTE: &str = "route";

/// The number of a step.
const SEQUENCE: &str = "sequence";

/// One step of the directions.
struct Step {
    /// Its number, `None` when it names none.
    number: Option<i64>,
    /// Its words, `None` when it says nothing beside its route.
    words: Option<String>,
    /// Its route.
    route: Option<Route>,
}

/// Writes the words of the steps `element` lists as one `DV_TEXT`, and the one
/// route of them all.
///
/// # Errors
///
/// Returns [`MappingCodeError`] when an entry is no `Dosage`.
pub fn to_openehr(element: &Value) -> Result<Ports, MappingCodeError> {
    let sent = element.as_array().unwrap_or_default();
    let mut steps = sent.iter().map(step).collect::<Result<Vec<_>, _>>()?;
    let alike = sent
        .iter()
        .all(|step| step.get(ROUTE) == sent.first().and_then(|first| first.get(ROUTE)));
    let route = steps.first().and_then(|first| first.route.as_ref());
    // A route its cell has no place for stands in the words as well.
    let apart = !alike || route.is_some_and(|route| route.held.is_none());
    let held = route
        .and_then(|route| route.held.clone())
        .filter(|_| !apart);
    let texts = if !apart && steps.iter().all(|step| step.words.is_none()) {
        Vec::new()
    } else {
        lines(&mut steps, apart)
    };
    let ports = joined::to_openehr(&Value::Array(
        texts.into_iter().map(Value::String).collect(),
    ))?;
    Ok(match held {
        Some(route) => ports.with(ROUTES, route),
        None => ports,
    })
}

/// Reads one step.
fn step(sent: &Value) -> Result<Step, MappingCodeError> {
    Ok(Step {
        number: number(sent)?,
        words: overall::in_words(DOSAGE_TEXTS, sent)?,
        route: overall::route(DOSAGE_TEXTS, sent)?,
    })
}

/// Says each of `steps` in a line, in the order they are taken, with its route
/// when the steps are `apart` in it.
fn lines(steps: &mut [Step], apart: bool) -> Vec<String> {
    steps.sort_by_key(|step| (step.number.is_none(), step.number));
    let several = steps.len() > 1;
    let numbered = steps.iter().any(|step| step.number.is_some());
    let unclear = steps
        .iter()
        .zip(steps.iter().skip(1))
        .any(|(one, next)| next.number.is_none() || one.number == next.number);
    let named = several && numbered && (unclear || apart);
    let mut before = None;
    let mut said = Vec::with_capacity(steps.len());
    for step in steps.iter() {
        let place = match step.number {
            _ if !named => String::new(),
            Some(number) if before == Some(number) => {
                format!("step {number}, at the same time: ")
            }
            Some(number) => format!("step {number}: "),
            None => String::from("a step whose place is not stated: "),
        };
        let words = step.words.as_deref().unwrap_or("no directions stated");
        let route = match step.route {
            _ if !apart => String::new(),
            Some(ref route) => format!(", route: {}", route.words),
            None => String::from(", route not stated"),
        };
        said.push(format!("{place}{words}{route}"));
        before = step.number;
    }
    said
}

/// Returns the sequence number of `step`, `None` when it names none.
fn number(step: &Value) -> Result<Option<i64>, MappingCodeError> {
    step.get(SEQUENCE)
        .map(|number| match *number {
            Value::Number(ref number) => number
                .as_str()
                .parse()
                .map_err(|_refused| refused(DOSAGE_TEXTS, "a sequence number is no integer")),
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
