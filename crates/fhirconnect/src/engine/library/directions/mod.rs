// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The function between an R4 `Dosage` and the directions of a medication
//! order.
//!
//! R4 states in one element how a medicine is to be taken. openEHR keeps it
//! at four levels: the dosage (`openEHR-EHR-CLUSTER.dosage.v2`) with its
//! pattern of a day (`openEHR-EHR-CLUSTER.timing_daily.v1`), the therapeutic
//! direction around it with the pattern of repetition
//! (`openEHR-EHR-CLUSTER.timing_nondaily.v1`), its bounds and its count, and
//! the order (`openEHR-EHR-INSTRUCTION.medication_order.v3`) with the routes
//! and the maximum doses. What one level says changes what another means, so
//! one function reads and writes them together, all but the amount and the
//! rate, which data-type mappings carry.
//!
//! What has a place goes there. What has none is said in words: a rhythm in
//! the timing description or in `Timing.code.text` (the module `rhythm`), anything
//! else in the text of the dosage. No specification defines the function:
//! our own design.

#![expect(
    clippy::disallowed_types,
    reason = "the function reads whole clusters as openEHR canonical JSON, the value seam of openehr-mapping-core"
)]

mod limits;
pub mod overall;
mod rhythm;
mod sequence;
mod words;

use fhir_types::codec::Value;
use fhir_types::r4::codeable_concept::CodeableConcept;
use fhir_types::r4::dosage::Dosage;
use fhir_types::r4::dosage::DosageAsNeeded;
use fhir_types::r4::primitives;
use openehr_rm::v1_2::data_types::text::dv_coded_text::DvCodedText;
use openehr_rm::v1_2::data_types::text::dv_text::DvTextData;
use serde_json::json;

use crate::engine::lens::Lens;
use crate::engine::lens::coded_text::CodedTextLens;
use crate::engine::lens::text::TextLens;
use crate::engine::library::cell;
use crate::engine::library::datum;
use crate::engine::library::datum_value;
use crate::engine::library::decode;
use crate::engine::library::encode;
use crate::engine::library::refused;
use crate::engine::traverse::functions::Datum;
use crate::engine::traverse::functions::MappingCodeError;
use crate::engine::traverse::functions::Ports;

/// The name of the function.
pub const DIRECTIONS: &str = "dosageToDirections";

/// The text of the dosage.
const TEXT: &str = "items[at0178]";

/// The place of the dosage among those of its direction.
const DOSAGE_SEQUENCE: &str = "items[at0164]";

/// The place of the direction around the dosage in the sequence of the
/// directions.
const DIRECTION_SEQUENCE: &str = "../items[at0057]";

/// The direction around the dosage, read for how many dosages it holds.
const DIRECTION: &str = "../../items[openEHR-EHR-CLUSTER.therapeutic_direction.v1]";

/// The activity around the dosage, read for how many directions it holds.
const ACTIVITY: &str = "../../../../activities[at0001]";

/// The dose as a formula.
const FORMULA: &str = "items[at0135]";

/// The dose in another unit.
const ALTERNATE: &str = "items[at0176]";

/// The rate of the administration.
const RATE: &str = "items[at0134]";

/// How long one dose takes.
const TAKES: &str = "items[at0102]";

/// The whole daily timing, read as it stands.
const DAILY: &str = "items[openEHR-EHR-CLUSTER.timing_daily.v1]";

/// The frequency within a day.
const DAILY_FREQUENCY: &str = "items[openEHR-EHR-CLUSTER.timing_daily.v1]/items[at0003]";

/// The interval between doses within a day.
const DAILY_INTERVAL: &str = "items[openEHR-EHR-CLUSTER.timing_daily.v1]/items[at0014]";

/// The times of day.
const DAILY_TIMES: &str = "items[openEHR-EHR-CLUSTER.timing_daily.v1]/items[at0004]";

/// The words of the timing.
const DAILY_WORDS: &str = "items[openEHR-EHR-CLUSTER.timing_daily.v1]/items[at0027]";

/// Whether the medicine is for when it is needed.
const AS_REQUIRED: &str = "items[openEHR-EHR-CLUSTER.timing_daily.v1]/items[at0024]";

/// What the medicine is needed for.
const REQUIRED_FOR: &str = "items[openEHR-EHR-CLUSTER.timing_daily.v1]/items[at0025]";

/// The whole repetition timing beside the dosage, read as it stands.
const REPETITION: &str = "../items[openEHR-EHR-CLUSTER.timing_nondaily.v1]";

/// The interval of days, weeks, months or years between doses.
const REPETITION_INTERVAL: &str = "../items[openEHR-EHR-CLUSTER.timing_nondaily.v1]/items[at0002]";

/// The number of doses per week, month or year.
const REPETITION_FREQUENCY: &str = "../items[openEHR-EHR-CLUSTER.timing_nondaily.v1]/items[at0022]";

/// The days of the week.
const REPETITION_DAYS: &str = "../items[openEHR-EHR-CLUSTER.timing_nondaily.v1]/items[at0003]";

/// How long the direction holds.
const HOLDS: &str = "../items[at0066]";

/// How many administrations there are in all.
const COUNT: &str = "../items[at0172]";

/// When the direction starts.
const STARTS: &str = "../items[at0178]";

/// When the direction stops.
const STOPS: &str = "../items[at0179]";

/// The routes of the order.
const ROUTES: &str = "../../items[at0091]";

/// Each maximum dose of the order, read as it stands.
const LIMITS: &str = "../../items[at0062]/items[at0051]";

/// The amount of a maximum dose.
const LIMIT_AMOUNT: &str = "../../items[at0062]/items[at0051]/items[at0130]";

/// The period of a maximum dose.
const LIMIT_PERIOD: &str = "../../items[at0062]/items[at0051]/items[at0053]";

/// The ports of the function.
pub const PORTS: &[&str] = &[
    TEXT,
    DOSAGE_SEQUENCE,
    DIRECTION_SEQUENCE,
    DIRECTION,
    ACTIVITY,
    FORMULA,
    ALTERNATE,
    RATE,
    TAKES,
    DAILY,
    DAILY_FREQUENCY,
    DAILY_INTERVAL,
    DAILY_TIMES,
    DAILY_WORDS,
    AS_REQUIRED,
    REQUIRED_FOR,
    REPETITION,
    REPETITION_INTERVAL,
    REPETITION_FREQUENCY,
    REPETITION_DAYS,
    HOLDS,
    COUNT,
    STARTS,
    STOPS,
    ROUTES,
    LIMITS,
    LIMIT_AMOUNT,
    LIMIT_PERIOD,
];

/// The ports the function reads or writes one value per instance at.
pub const REPEATING_PORTS: &[&str] = &[
    DAILY_TIMES,
    REPETITION_DAYS,
    ROUTES,
    LIMITS,
    LIMIT_AMOUNT,
    LIMIT_PERIOD,
];

/// The members of the `Dosage` the function carries.
pub const MEMBERS: &[&str] = &[
    "sequence",
    "text",
    "additionalInstruction",
    "patientInstruction",
    "timing",
    "asNeeded",
    "site",
    "route",
    "method",
    "maxDosePerPeriod",
    "maxDosePerAdministration",
    "maxDosePerLifetime",
];

/// Returns `element`, a `Dosage`, with its maximum dose in its text when one of
/// `others` states another one or none, and `None` when it stands as sent.
///
/// The order holds a maximum dose for all its dosages, so one that is not
/// theirs together is kept with the dosage it belongs to.
///
/// # Errors
///
/// Returns [`MappingCodeError`] when an entry is no `Dosage` or states a
/// maximum dose the record cannot keep.
pub fn among(element: &Value, others: &[&Value]) -> Result<Option<Value>, MappingCodeError> {
    let mut dosage: Dosage = decode(DIRECTIONS, "Dosage", element)?;
    let Some(own) = limits::over_a_period(&dosage)? else {
        return Ok(None);
    };
    let mut alike = true;
    for other in others {
        let other: Dosage = decode(DIRECTIONS, "Dosage", other)?;
        alike &= limits::over_a_period(&other)?.as_ref() == Some(&own);
    }
    if alike {
        return Ok(None);
    }
    let said = limits::said(&own);
    dosage.max_dose_per_period = None;
    let text = dosage.text.take().and_then(|held| held.value);
    dosage.text = words::beside(text, vec![said]).map(primitives::String::from);
    encode(DIRECTIONS, &dosage).map(Some)
}

/// Writes how the medicine of a `Dosage` is to be taken.
///
/// # Errors
///
/// Returns [`MappingCodeError`] when the element is no `Dosage`, when it
/// carries a modifier extension, which changes a meaning the record cannot
/// follow, and when a maximum dose or a concept holds what its cell refuses.
pub fn to_openehr(element: &Value) -> Result<Ports, MappingCodeError> {
    let dosage: Dosage = decode(DIRECTIONS, "Dosage", element)?;
    let modified = !dosage.modifier_extension.is_empty()
        || dosage
            .timing
            .as_ref()
            .is_some_and(|timing| !timing.modifier_extension.is_empty());
    if modified {
        return Err(refused(
            DIRECTIONS,
            "a modifier extension changes how the medicine is to be taken, and the record has no \
             place for it",
        ));
    }
    let mut beside: Vec<String> = Vec::new();
    let mut ports = match dosage.timing {
        Some(ref timing) => rhythm::to_openehr(timing, &mut beside)?,
        None => Ports::new(),
    };
    if let Some(ref number) = dosage.sequence {
        ports = ports.with(DIRECTION_SEQUENCE, sequence::to_openehr(number)?);
    }
    ports = match dosage.as_needed {
        Some(DosageAsNeeded::Boolean(ref needed)) if needed.value == Some(true) => {
            ports.with(AS_REQUIRED, as_required())
        }
        Some(DosageAsNeeded::CodeableConcept(ref reason)) => ports
            .with(AS_REQUIRED, as_required())
            .with(REQUIRED_FOR, datum("DV_TEXT", &concept_in(reason)?)),
        _ => ports,
    };
    // NOTE: no specification governs this: our own design, the order holds the route for all its
    // dosages, so a dosage that states none says so beside one that does.
    ports = match dosage.route {
        Some(ref route) => ports.with(ROUTES, datum("DV_TEXT", &concept_in(route)?)),
        None => ports.with_none(ROUTES),
    };
    ports = limits::to_openehr(&dosage, ports, &mut beside)?;
    words::instructions(&dosage, &mut beside);
    let text = dosage.text.as_ref().and_then(|held| held.value.clone());
    if let Some(text) = words::beside(text, beside) {
        ports = ports.with(TEXT, text_datum(text));
    }
    Ok(ports)
}

/// Reads how a medicine is to be taken back as a `Dosage`.
///
/// # Errors
///
/// Returns [`MappingCodeError`] when a port holds a value of another class
/// than it admits, a concept its cell refuses, or a sequence R4 has no number
/// for.
pub fn to_fhir(ports: &Ports) -> Result<Option<Value>, MappingCodeError> {
    let mut beside: Vec<String> = Vec::new();
    // The dose and the rate as quantities are rows of their own. What R4 has no element for is
    // said, so a dose written as a formula never goes out as no dose.
    for (port, name) in [
        (FORMULA, "dose formula"),
        (ALTERNATE, "alternate dose"),
        (RATE, "rate"),
    ] {
        let carried = |held: &Datum| port == RATE && held.class() == "DV_QUANTITY";
        if let Some(held) = ports.get(port).filter(|held| !carried(held)) {
            beside.push(format!("{name}: {}", words::value(Some(held.value()))));
        }
    }
    let mut dosage = Dosage {
        timing: rhythm::to_fhir(ports, &mut beside)?,
        as_needed: needed(ports)?,
        ..Dosage::default()
    };
    dosage.sequence = sequence::to_fhir(ports, &mut beside)?;
    routes_out(ports.all(ROUTES), &mut dosage, &mut beside)?;
    limits::to_fhir(ports, &mut dosage, &mut beside);
    let text = match ports.get(TEXT) {
        Some(held) => Some(datum_value::<DvTextData>(DIRECTIONS, TEXT, held)?.value),
        None => None,
    };
    dosage.text = words::beside(text, beside).map(primitives::String::from);
    if dosage == Dosage::default() {
        return Ok(None);
    }
    encode(DIRECTIONS, &dosage).map(Some)
}

/// Writes the one route `held` names, and says several of them in `beside`.
fn routes_out(
    held: &[Datum],
    dosage: &mut Dosage,
    beside: &mut Vec<String>,
) -> Result<(), MappingCodeError> {
    let mut routes: Vec<CodeableConcept> = Vec::new();
    for held in held {
        let route = concept_out(ROUTES, held)?;
        if !routes.contains(&route) {
            routes.push(route);
        }
    }
    // NOTE: CKM medication_order.v3 at0091 stands on the order and says of no dosage which route
    // is its own, and R4 Dosage.route holds one.
    if let [ref only] = *routes.as_slice() {
        dosage.route = Some(only.clone());
    } else if !routes.is_empty() {
        let named: Vec<String> = routes.iter().map(words::concept).collect();
        beside.push(format!(
            "the order names more than one route, and not which is for this dosage: {}",
            named.join(", ")
        ));
    }
    Ok(())
}

/// Reads whether the medicine is for when it is needed, and what for.
///
/// R4 `Dosage.asNeeded[x]` holds the Boolean or the reason, and the reason
/// alone says both.
fn needed(ports: &Ports) -> Result<Option<DosageAsNeeded>, MappingCodeError> {
    if let Some(held) = ports.get(REQUIRED_FOR) {
        let reason = concept_out(REQUIRED_FOR, held)?;
        return Ok(Some(DosageAsNeeded::CodeableConcept(Box::new(reason))));
    }
    let needed = ports
        .get(AS_REQUIRED)
        .and_then(|held| held.value().get("value"))
        .and_then(serde_json::Value::as_bool);
    Ok(needed
        .filter(|needed| *needed)
        .map(|needed| DosageAsNeeded::Boolean(primitives::Boolean::from(needed))))
}

/// Returns the datum that a medicine is for when it is needed.
fn as_required() -> Datum {
    Datum::new(
        "DV_BOOLEAN",
        json!({ "_type": "DV_BOOLEAN", "value": true }),
    )
}

/// Returns the datum of a plain text.
fn text_datum(value: String) -> Datum {
    datum(
        "DV_TEXT",
        &DvTextData {
            value,
            hyperlink: None,
            formatting: None,
            mappings: None,
            language: None,
            encoding: None,
        },
    )
}

/// Writes a concept as a `DV_TEXT` through the engine's own cell.
fn concept_in(concept: &CodeableConcept) -> Result<DvTextData, MappingCodeError> {
    Lens::<DvTextData, CodeableConcept>::put(&TextLens, concept, None)
        .map_err(|source| cell(DIRECTIONS, source))
}

/// Reads the text or the coded text at `port` as a concept.
///
/// A node the archetype constrains to `DV_TEXT` holds a `DV_CODED_TEXT` too,
/// its subtype in the openEHR Reference Model.
fn concept_out(port: &str, held: &Datum) -> Result<CodeableConcept, MappingCodeError> {
    let coded = held.value().get("defining_code").is_some();
    if coded {
        let text: DvCodedText = datum_value(DIRECTIONS, port, held)?;
        return Lens::<DvCodedText, CodeableConcept>::get(&CodedTextLens::unbound(), &text)
            .map_err(|source| cell(DIRECTIONS, source));
    }
    let text: DvTextData = datum_value(DIRECTIONS, port, held)?;
    Lens::<DvTextData, CodeableConcept>::get(&TextLens, &text)
        .map_err(|source| cell(DIRECTIONS, source))
}
