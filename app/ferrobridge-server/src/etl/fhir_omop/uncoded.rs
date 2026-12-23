// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The row of a resource coded by text alone (`docs/architecture.md` §5.6).
//!
//! The guide's maps read codings only, and it has unmapped content receive
//! "`concept_id=0` with complete source text preservation in `_source_value`
//! fields"
//! (<https://hl7.org/fhir/uv/omop/2.0.0/en/CodeableConceptPattern.html>, "Free
//! Text in `CodeableConcepts`").

#![expect(
    clippy::disallowed_types,
    reason = "a map's columns are read as the JSON the engine writes"
)]

use serde_json::{Map, Value};

use super::tables::Event;

/// The characters a `*_source_value` column holds, `varchar(50)` in CDM v5.4.
const WIDTH: usize = 50;

/// Fills the concept `columns` of `table` lacks from the text `resource` is
/// coded by, and returns what the run report counts it under.
pub(super) fn fill(
    resource: &Value,
    table: &str,
    columns: &mut Map<String, Value>,
) -> Vec<&'static str> {
    let kind = resource.get("resourceType").and_then(Value::as_str);
    // The concept of an allergy's row is its type; the substance is the value.
    let (concept, value, source) = if kind == Some("AllergyIntolerance") {
        (
            String::from("value_as_concept_id"),
            String::from("value_source_value"),
            None,
        )
    } else {
        let Some(prefix) = Event::of_table(table).map(|event| event.prefix) else {
            return Vec::new();
        };
        (
            format!("{prefix}_concept_id"),
            format!("{prefix}_source_value"),
            Some(format!("{prefix}_source_concept_id")),
        )
    };
    if columns.contains_key(&concept) {
        return Vec::new();
    }
    let Some(text) = kind.and_then(|kind| text(resource, kind)) else {
        return Vec::new();
    };
    let kept: String = text.chars().take(WIDTH).collect();
    let mut counted = vec!["a text with no code"];
    if kept.len() < text.len() {
        counted.push("a text cut to the width of its column");
    }
    columns.insert(value, Value::String(kept));
    for column in [Some(concept), source].into_iter().flatten() {
        columns.insert(column, Value::from(0));
    }
    counted
}

/// Returns the text of the code of `resource`, of type `kind`: its `text`, or
/// the display of its first coding, `None` when a coding has a code.
fn text<'a>(resource: &'a Value, kind: &str) -> Option<&'a str> {
    let element = resource.get(match kind {
        "Condition" | "Procedure" | "Observation" | "AllergyIntolerance" => "code",
        "Immunization" => "vaccineCode",
        "MedicationStatement" => "medicationCodeableConcept",
        _ => return None,
    })?;
    let codings = element
        .get("coding")
        .and_then(Value::as_array)
        .map_or_default(Vec::as_slice);
    if codings.iter().any(|coding| coding.get("code").is_some()) {
        return None;
    }
    std::iter::once(element.get("text"))
        .chain(codings.iter().map(|coding| coding.get("display")))
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .find(|text| !text.is_empty())
}

#[cfg(test)]
#[expect(
    clippy::disallowed_types,
    reason = "the resources are FHIR JSON written for the case"
)]
mod tests {
    use serde_json::{Value, json};

    use super::fill;

    /// The columns `resource` fills in `table`, and how many counts it adds.
    fn filled(resource: &Value, table: &str, columns: &Value) -> (Value, usize) {
        let mut columns = columns.as_object().expect("the columns").clone();
        let counted = fill(resource, table, &mut columns).len();
        (Value::Object(columns), counted)
    }

    #[test]
    fn the_first_text_of_a_code_with_no_coding_is_kept() {
        let expected = json!({"condition_concept_id": 0, "condition_source_value": "Sore knee",
                              "condition_source_concept_id": 0});
        for code in [
            json!({"text": " Sore knee "}),
            json!({"text": "Sore knee", "coding": [{"display": "Knee"}]}),
            json!({"text": "", "coding": [{"display": "Sore knee"}]}),
        ] {
            assert_eq!(
                (expected.clone(), 1),
                filled(
                    &json!({"resourceType": "Condition", "code": code}),
                    "condition_occurrence",
                    &json!({})
                ),
                "{code}"
            );
        }
    }

    #[test]
    fn a_code_and_a_concept_are_left_alone() {
        let coded = json!({"resourceType": "Condition",
                           "code": {"text": "Sore knee", "coding": [{"code": "1"}]}});
        assert_eq!(
            (json!({}), 0),
            filled(&coded, "condition_occurrence", &json!({}))
        );
        let uncoded = json!({"resourceType": "Condition", "code": {"text": "Sore knee"}});
        let columns = json!({"condition_concept_id": 7});
        assert_eq!(
            (columns.clone(), 0),
            filled(&uncoded, "condition_occurrence", &columns)
        );
        let nothing = json!({"resourceType": "Condition", "code": {"text": "  "}});
        assert_eq!(
            (json!({}), 0),
            filled(&nothing, "condition_occurrence", &json!({}))
        );
    }

    #[test]
    fn a_long_text_is_cut_at_a_character() {
        let text = "é".repeat(51);
        let resource = json!({"resourceType": "Procedure", "code": {"text": text}});
        let (columns, counted) = filled(&resource, "procedure_occurrence", &json!({}));
        assert_eq!(
            Some("é".repeat(50).as_str()),
            columns["procedure_source_value"].as_str()
        );
        assert_eq!(2, counted, "the text and the cut are both counted");
    }

    #[test]
    fn an_allergy_keeps_its_type_and_the_text_of_its_substance() {
        let resource = json!({"resourceType": "AllergyIntolerance", "code": {"text": "Latex"}});
        assert_eq!(
            (
                json!({"observation_concept_id": 7, "value_as_concept_id": 0,
                       "value_source_value": "Latex"}),
                1
            ),
            filled(
                &resource,
                "observation",
                &json!({"observation_concept_id": 7})
            )
        );
    }
}
