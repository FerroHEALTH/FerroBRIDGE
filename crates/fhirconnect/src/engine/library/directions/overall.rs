// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The directions of an order that holds no dosage of its own in structure.
//!
//! A medicine of a patient summary and of a discharge report is one
//! `openEHR-EHR-INSTRUCTION.medication_order.v3` with one narrative for the
//! whole (`at0009`), any number of routes (`at0091`) and of maximum doses
//! (`at0051`). None of them names the dosage it belongs to, so several routes
//! or maximum doses are named in the text of the dosage and none is picked.
//! Going in, a dosage that sends its structure and no text is said in words
//! ([`in_words`]). No specification defines either: our own design.

use fhir_types::codec::Value;
use fhir_types::r4::dosage::Dosage;
use fhir_types::r4::dosage::DosageAsNeeded;
use fhir_types::r4::dosage::DosageDoseAndRateDose;
use fhir_types::r4::dosage::DosageDoseAndRateRate;
use fhir_types::r4::primitives;
use fhir_types::r4::range::Range;
use fhir_types::r4::ratio::Ratio;
use fhir_types::r4::timing::TimingRepeatBounds;

use crate::engine::library::datum;
use crate::engine::library::decode;
use crate::engine::library::directions::LIMITS;
use crate::engine::library::directions::concept_in;
use crate::engine::library::directions::limits;
use crate::engine::library::directions::limits::quantity;
use crate::engine::library::directions::routes_out;
use crate::engine::library::directions::words;
use crate::engine::library::encode;
use crate::engine::library::refused;
use crate::engine::traverse::functions::MappingCodeError;
use crate::engine::traverse::functions::Ports;

/// The name of the function.
pub const ORDER_DIRECTIONS: &str = "orderDirections";

/// The narrative of the whole order.
const NARRATIVE: &str = "items[at0009]";

/// The routes of the order.
const ORDER_ROUTES: &str = "items[at0091]";

/// Each maximum dose of the order, read as it stands.
const ORDER_LIMITS: &str = "items[at0062]/items[at0051]";

/// The ports of the function.
pub const PORTS: &[&str] = &[NARRATIVE, ORDER_ROUTES, ORDER_LIMITS];

/// The ports the function reads one value per instance at.
pub const REPEATING_PORTS: &[&str] = &[ORDER_ROUTES, ORDER_LIMITS];

/// The members of the `Dosage` the function stores.
pub const READS: &[&str] = &["route"];

/// Writes the route of a `Dosage`; its words are written with those of the
/// other dosages.
///
/// # Errors
///
/// Returns [`MappingCodeError`] when the element is no `Dosage` or its route
/// holds what the cell refuses.
pub fn to_openehr(element: &Value) -> Result<Ports, MappingCodeError> {
    let dosage: Dosage = decode(ORDER_DIRECTIONS, "Dosage", element)?;
    Ok(match dosage.route {
        Some(ref route) => Ports::new().with(ORDER_ROUTES, datum("DV_TEXT", &concept_in(route)?)),
        None => Ports::new(),
    })
}

/// Reads the narrative, the route and the maximum dose of an order as one
/// `Dosage`.
///
/// # Errors
///
/// Returns [`MappingCodeError`] when a route holds a concept its cell refuses.
pub fn to_fhir(ports: &Ports) -> Result<Option<Value>, MappingCodeError> {
    let mut beside: Vec<String> = Vec::new();
    let mut dosage = Dosage::default();
    routes_out(ports.all(ORDER_ROUTES), &mut dosage, &mut beside)?;
    let held = Ports::new().with_each(LIMITS, ports.all(ORDER_LIMITS).to_vec());
    limits::to_fhir(&held, &mut dosage, &mut beside);
    let text = ports
        .get(NARRATIVE)
        .and_then(|held| held.value().get("value"))
        .and_then(|held| held.as_str())
        .map(str::to_owned);
    dosage.text = words::beside(text, beside).map(primitives::String::from);
    if dosage == Dosage::default() {
        return Ok(None);
    }
    encode(ORDER_DIRECTIONS, &dosage).map(Some)
}

/// Says all that `element`, a `Dosage` with no text, states beside its route,
/// `None` when it states nothing.
///
/// # Errors
///
/// Returns [`MappingCodeError`] when the element is no `Dosage`, and when a
/// modifier extension changes how the medicine is to be taken.
pub(in crate::engine::library) fn in_words(
    code: &str,
    element: &Value,
) -> Result<Option<String>, MappingCodeError> {
    let dosage: Dosage = decode(code, "Dosage", element)?;
    let modified = !dosage.modifier_extension.is_empty()
        || dosage
            .timing
            .as_ref()
            .is_some_and(|timing| !timing.modifier_extension.is_empty());
    if modified {
        return Err(refused(
            code,
            "a modifier extension changes how the medicine is to be taken, and the record has no \
             place for it",
        ));
    }
    let mut said: Vec<String> = Vec::new();
    for one in &dosage.dose_and_rate {
        match one.dose {
            Some(DosageDoseAndRateDose::Quantity(ref dose)) => said.push(quantity(dose)),
            Some(DosageDoseAndRateDose::Range(ref dose)) => said.extend(range(dose)),
            None => {}
        }
        let rate = match one.rate {
            Some(DosageDoseAndRateRate::Quantity(ref rate)) => Some(quantity(rate)),
            Some(DosageDoseAndRateRate::Range(ref rate)) => range(rate),
            Some(DosageDoseAndRateRate::Ratio(ref rate)) => Some(ratio(rate)),
            None => None,
        };
        said.extend(rate.map(|rate| format!("rate: {rate}")));
    }
    said.extend(timing(&dosage));
    match dosage.as_needed {
        Some(DosageAsNeeded::Boolean(ref needed)) if needed.value == Some(true) => {
            said.push(String::from("when needed"));
        }
        Some(DosageAsNeeded::CodeableConcept(ref reason)) => {
            said.push(format!("when needed for {}", words::concept(reason)));
        }
        _ => {}
    }
    if let Some(ref most) = dosage.max_dose_per_period {
        said.push(format!("at most {}", ratio(most)));
    }
    limits::others(&dosage, &mut said);
    words::instructions(&dosage, &mut said);
    Ok(words::beside(None, said))
}

/// Says when the medicine of `dosage` is taken and for how long.
fn timing(dosage: &Dosage) -> Vec<String> {
    let Some(ref timing) = dosage.timing else {
        return Vec::new();
    };
    let mut said: Vec<String> = timing
        .code
        .iter()
        .map(words::concept)
        .filter(|code| !code.is_empty())
        .collect();
    said.extend(
        timing
            .event
            .iter()
            .filter_map(|event| Some(format!("at {}", event.value.as_ref()?))),
    );
    let Some(ref repeat) = timing.repeat else {
        return said;
    };
    said.extend(words::repeat(repeat));
    match repeat.bounds {
        Some(TimingRepeatBounds::Duration(ref held)) => {
            let unit = held
                .unit
                .as_ref()
                .and_then(|unit| unit.value.as_deref())
                .or_else(|| words::code_of(held.code.as_ref()))
                .unwrap_or_default();
            let comparator = words::code_of(held.comparator.as_ref())
                .map_or_default(|comparator| format!("{comparator} "));
            let value = words::amount(held.value.as_ref()).unwrap_or_default();
            said.push(format!("for {comparator}{value} {unit}"));
        }
        Some(TimingRepeatBounds::Range(ref held)) => {
            said.extend(range(held).map(|range| format!("for {range}")));
        }
        Some(TimingRepeatBounds::Period(ref held)) => {
            for (word, at) in [("from", held.start.as_ref()), ("until", held.end.as_ref())] {
                if let Some(at) = at.and_then(|at| at.value.as_ref()) {
                    said.push(format!("{word} {at}"));
                }
            }
        }
        None => {}
    }
    said
}

/// Says a range: `500 mg to 1000 mg`, `at least 500 mg`.
fn range(held: &Range) -> Option<String> {
    let low = held.low.as_ref().map(quantity);
    let high = held.high.as_ref().map(quantity);
    match (low, high) {
        (Some(low), Some(high)) => Some(format!("{low} to {high}")),
        (Some(low), None) => Some(format!("at least {low}")),
        (None, Some(high)) => Some(format!("at most {high}")),
        (None, None) => None,
    }
}

/// Says a ratio: `4 g per 1 d`, and which of its sides is not stated.
fn ratio(held: &Ratio) -> String {
    let side = |held: Option<&fhir_types::r4::quantity::Quantity>| {
        held.map_or_else(|| String::from("not stated"), quantity)
    };
    format!(
        "{} per {}",
        side(held.numerator.as_ref()),
        side(held.denominator.as_ref())
    )
}

#[cfg(test)]
mod tests {
    use fhir_types::codec::Value;

    use super::in_words;

    /// The words of the dosage `text` holds in JSON.
    fn words(text: &str) -> Option<String> {
        let dosage: Value = serde_json::from_str(text).expect("the dosage should be JSON");
        in_words("test", &dosage).expect("the dosage should be said")
    }

    #[test]
    fn a_dose_when_needed_is_said_whole() {
        let said = words(
            r#"{"asNeededBoolean":true,
                "timing":{"repeat":{"frequency":4,"period":1,"periodUnit":"d"}},
                "doseAndRate":[{"doseQuantity":{"value":500,"unit":"mg"}}],
                "maxDosePerPeriod":{"numerator":{"value":2,"unit":"g"},
                                    "denominator":{"value":1,"unit":"d"}}}"#,
        );
        assert_eq!(
            said.as_deref(),
            Some("500 mg; 4 times per 1 d; when needed; at most 2 g per 1 d")
        );
    }

    #[test]
    fn a_route_alone_says_nothing_more() {
        assert_eq!(words(r#"{"route":{"text":"oral"}}"#), None);
    }
}
