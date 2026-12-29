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
//! (`in_words`), and one that sends both keeps the structure after its text.
//! No specification defines either: our own design.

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
use crate::engine::traverse::functions::Datum;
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

/// What an order can hold beside its narrative that says the same directions in another form.
///
/// The function reads none of it: the directions for a machine, those for a purpose of their own,
/// the reason a dose was calculated by, the dose of a whole day, and the structured dose and timing.
/// Each is untrue once the narrative says something else (CKM `medication_order.v3` `at0047`,
/// `at0173`, `at0174`, `at0150`, and the archetype its slot `at0177` is designed for, which can be a
/// specialised one).
pub const SAID_AGAIN: &[&str] = &[
    "items[at0047]",
    "items[at0173]",
    "items[at0174]",
    "items[at0062]/items[at0150]",
    "items[openEHR-EHR-CLUSTER.therapeutic_direction.v1]",
];

/// The attribute beside the `description` of an activity that says when the order is carried out,
/// so it is untrue as well once the narrative says something else (openEHR RM EHR IM,
/// `ACTIVITY.timing`).
pub const TIMING: &str = "timing";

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

/// Says all that `element`, a `Dosage`, states beside its route: its text, and
/// after it what of its structure the text does not say in the same words.
/// `None` when it states nothing.
///
/// A modifier extension is not said. R4 lets nobody ignore one, so whoever
/// stores the words asks for it ([`crate::engine::kept`]).
///
/// # Errors
///
/// Returns [`MappingCodeError`] when the element is no `Dosage`.
pub(in crate::engine::library) fn in_words(
    code: &str,
    element: &Value,
) -> Result<Option<String>, MappingCodeError> {
    let dosage: Dosage = decode(code, "Dosage", element)?;
    let mut said: Vec<String> = Vec::new();
    for one in &dosage.dose_and_rate {
        // R4 `type`: "the kind of dose or rate specified, for example, ordered or calculated".
        let kind = one
            .r#type
            .as_ref()
            .map(words::concept)
            .filter(|kind| !kind.is_empty())
            .map_or_default(|kind| format!(" ({kind})"));
        let dose = match one.dose {
            Some(DosageDoseAndRateDose::Quantity(ref dose)) => Some(quantity(dose)),
            Some(DosageDoseAndRateDose::Range(ref dose)) => range(dose),
            None => None,
        };
        said.extend(dose.map(|dose| format!("{dose}{kind}")));
        let rate = match one.rate {
            Some(DosageDoseAndRateRate::Quantity(ref rate)) => Some(quantity(rate)),
            Some(DosageDoseAndRateRate::Range(ref rate)) => range(rate),
            Some(DosageDoseAndRateRate::Ratio(ref rate)) => Some(ratio(rate)),
            None => None,
        };
        said.extend(rate.map(|rate| format!("rate: {rate}{kind}")));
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
    let text = dosage.text.and_then(|text| text.value);
    Ok(words::beside(text, said))
}

/// The route of a dosage.
pub(in crate::engine::library) struct Route {
    /// The value of the order's route, `None` when its cell has no place for
    /// what the route holds.
    pub(in crate::engine::library) held: Option<Datum>,
    /// What it says.
    pub(in crate::engine::library) words: String,
}

/// Reads the route of `element`, a `Dosage`.
///
/// # Errors
///
/// Returns [`MappingCodeError`] when the element is no `Dosage`.
pub(in crate::engine::library) fn route(
    code: &str,
    element: &Value,
) -> Result<Option<Route>, MappingCodeError> {
    let dosage: Dosage = decode(code, "Dosage", element)?;
    Ok(dosage.route.map(|route| Route {
        // NOTE: no specification governs this: our own design, a route the cell refuses is said in
        // words, so one route never keeps a whole document out of the record.
        held: concept_in(&route).ok().map(|text| datum("DV_TEXT", &text)),
        words: Some(words::concept(&route))
            .filter(|said| !said.is_empty())
            .unwrap_or_else(|| String::from("not stated")),
    }))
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
    fn a_text_that_says_less_than_the_structure_has_it_beside() {
        let said = words(
            r#"{"text":"Use as agreed",
                "timing":{"repeat":{"frequency":1,"period":1,"periodUnit":"wk"}},
                "doseAndRate":[{"type":{"text":"calculated"},
                                "doseQuantity":{"value":15,"unit":"mg"}}]}"#,
        );
        assert_eq!(
            said.as_deref(),
            Some("Use as agreed; 15 mg (calculated); once a week")
        );
    }

    #[test]
    fn a_frequency_nobody_knows_is_said_with_what_is_known() {
        const UNKNOWN: &str = r#"{"extension":[{
            "url":"http://hl7.org/fhir/StructureDefinition/data-absent-reason",
            "valueCode":"unknown"}]}"#;
        for (repeat, how_often) in [
            (
                r#""period":1,"periodUnit":"wk","_frequency":UNKNOWN"#,
                "per 1 wk, how many times is not stated",
            ),
            (
                r#""period":1,"periodUnit":"d","_frequency":UNKNOWN,"frequencyMax":3"#,
                "at most 3 times per 1 d, how many times is not stated",
            ),
            (
                r#""period":1,"periodUnit":"wk","frequency":1,"_frequencyMax":UNKNOWN"#,
                "once a week, how often at most is not stated",
            ),
            (r#""_frequency":UNKNOWN"#, "how often is not stated"),
        ] {
            let repeat = repeat.replace("UNKNOWN", UNKNOWN);
            let said = words(&format!(
                r#"{{"doseAndRate":[{{"doseQuantity":{{"value":500,"unit":"mg"}}}}],
                    "timing":{{"repeat":{{{repeat}}}}}}}"#
            ));
            assert_eq!(said, Some(format!("500 mg; {how_often}")));
        }
    }

    #[test]
    fn a_route_alone_says_nothing_more() {
        assert_eq!(words(r#"{"route":{"text":"oral"}}"#), None);
    }
}
