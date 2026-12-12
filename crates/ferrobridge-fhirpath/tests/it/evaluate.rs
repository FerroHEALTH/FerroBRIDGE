// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Evaluation through the public API, one behaviour per case, each citing
//! the clause it encodes.

use ferrobridge_fhirpath::eval::error::EvalError;
use ferrobridge_fhirpath::value::Item;

use super::support::{eval, eval_none, json, truth};

fn patient() -> fhir_types::codec::Value {
    json(
        r#"{
            "resourceType": "Patient",
            "id": "p1",
            "active": true,
            "birthDate": "1974-12-25",
            "_birthDate": {"extension": [{"url": "http://example.org/time", "valueTime": "14:35:45"}]},
            "name": [
                {"use": "official", "family": "Chalmers", "given": ["Peter", "James"]},
                {"use": "usual", "given": ["Jim"]}
            ],
            "deceasedBoolean": false
        }"#,
    )
}

#[test]
fn a_path_selects_every_repeat_in_order() {
    // N1 §3: each step selects the nodes with the label from the step before.
    let patient = patient();
    let given = eval("name.given", &patient).expect("evaluates");
    let texts: Vec<String> = given
        .iter()
        .map(|item| match item {
            Item::Node(node) => node
                .json()
                .and_then(|json| json.as_str())
                .unwrap_or_default()
                .to_owned(),
            other => other.to_string(),
        })
        .collect();
    assert_eq!(texts, ["Peter", "James", "Jim"]);
}

#[test]
fn a_leading_type_name_selects_the_context() {
    // N1 §3: a path may start with the type of the root node.
    let patient = patient();
    assert_eq!(
        truth(&eval("Patient.name.exists()", &patient).expect("evaluates")),
        Some(true)
    );
}

#[test]
fn a_type_name_that_is_not_the_context_is_an_error() {
    // N1 §3: the identifier must resolve to the type of the context.
    let patient = patient();
    assert!(matches!(
        eval("Encounter.status", &patient),
        Err(EvalError::ContextType { .. })
    ));
}

#[test]
fn an_element_the_type_does_not_define_is_an_error() {
    // N1 §3: an identifier that cannot be resolved signals an error.
    let patient = patient();
    assert!(matches!(
        eval("name.given1", &patient),
        Err(EvalError::UnknownElement { .. })
    ));
}

#[test]
fn a_choice_element_answers_to_its_name_without_the_suffix() {
    // FHIR R4 §2.9.1.1: choice elements are labelled without the [x] suffix.
    let patient = patient();
    assert_eq!(
        truth(&eval("deceased is boolean", &patient).expect("evaluates")),
        Some(true)
    );
    assert!(eval("deceasedBoolean", &patient).is_err());
}

#[test]
fn a_primitive_extension_is_reachable_from_the_value() {
    // FHIR R4 §2.9.1.2: a primitive has the children id and extension.
    let patient = patient();
    let found = eval(
        "birthDate.extension('http://example.org/time').exists()",
        &patient,
    )
    .expect("evaluates");
    assert_eq!(truth(&found), Some(true));
}

#[test]
fn an_empty_result_and_an_error_are_distinct() {
    // N1 §4.5: a single-input operator on several items signals an error.
    let patient = patient();
    assert_eq!(
        eval("name.suffix", &patient).expect("evaluates"),
        Vec::new()
    );
    assert!(matches!(
        eval("name.given + 'x'", &patient),
        Err(EvalError::Singleton { .. })
    ));
}

#[test]
fn comparison_across_precisions_is_empty() {
    // N1 §6.2: values of different precision compare as unknown.
    assert_eq!(
        truth(&eval_none("@2018-03 < @2018-03-01").expect("evaluates")),
        None
    );
    assert_eq!(
        truth(&eval_none("@2018-03-01T10:30:00 <= @2018-03-01T10:30:00.0").expect("evaluates")),
        Some(true)
    );
}

#[test]
fn decimals_are_exact() {
    // N1 §4.1.4: implementations should use fixed-precision decimals.
    assert_eq!(
        truth(&eval_none("0.1 + 0.2 = 0.3").expect("evaluates")),
        Some(true)
    );
    assert_eq!(
        truth(&eval_none("1.2 * 1.8 = 2.16").expect("evaluates")),
        Some(true)
    );
}

#[test]
fn integer_overflow_is_empty() {
    // N1 §6.6: arithmetic overflow results in empty.
    assert_eq!(eval_none("2147483647 + 1").expect("evaluates"), Vec::new());
}

#[test]
fn calendar_arithmetic_keeps_the_last_day_of_a_month() {
    // N1 §6.7.1: a day past the end of the resulting month becomes its last.
    let result = eval_none("@2015-01-31 + 1 month").expect("evaluates");
    assert_eq!(
        result.first().map(ToString::to_string),
        Some(String::from("2015-02-28"))
    );
}

#[test]
fn iif_evaluates_only_the_chosen_branch() {
    // N1 §5.5.1: short-circuit behaviour is expected in iif().
    assert_eq!(
        truth(&eval_none("iif(true, true, (1 | 2).single())").expect("evaluates")),
        Some(true)
    );
}

#[test]
fn a_node_debugs_without_its_content() {
    let patient = patient();
    let names = eval("name.family", &patient).expect("evaluates");
    let rendered = format!("{names:?}");
    assert!(rendered.contains("string"), "{rendered}");
    assert!(!rendered.contains("Chalmers"), "{rendered}");
}

#[test]
fn a_function_of_a_later_fhirpath_release_is_not_defined() {
    // N1 2.0.0 defines no lowBoundary(), sort() or trim().
    for expression in ["1.5.lowBoundary()", "(1 | 2).sort()", "' a '.trim()"] {
        assert!(
            matches!(
                eval_none(expression),
                Err(EvalError::UnknownFunction { .. })
            ),
            "{expression}"
        );
    }
}

#[test]
fn equivalence_ignores_case_and_decimal_precision() {
    // N1 §6.1.2.
    assert_eq!(
        truth(&eval_none("'Abc' ~ 'aBC'").expect("evaluates")),
        Some(true)
    );
    assert_eq!(
        truth(&eval_none("1.2 / 1.8 ~ 0.67").expect("evaluates")),
        Some(true)
    );
    assert_eq!(truth(&eval_none("{} ~ {}").expect("evaluates")), Some(true));
}

#[test]
fn a_coding_is_equivalent_by_system_and_code() {
    // FHIR R4 §2.9.1.6: display and version are ignored.
    let observation = json(
        r#"{"resourceType": "Observation", "status": "final",
            "code": {"coding": [{"system": "http://loinc.org", "code": "1", "display": "a"}]},
            "valueCodeableConcept": {"coding": [{"system": "http://loinc.org", "code": "1", "display": "b"}]}}"#,
    );
    let found = eval(
        "code.coding.first() ~ (value as CodeableConcept).coding.first()",
        &observation,
    )
    .expect("evaluates");
    assert_eq!(truth(&found), Some(true));
    let concepts = eval("code ~ (value as CodeableConcept)", &observation).expect("evaluates");
    assert_eq!(truth(&concepts), Some(true));
}

#[test]
fn a_fhir_quantity_in_wk_stays_a_definite_week() {
    // FHIR R4 fhirpath.html §2.9.1.3 maps a, mo, d, h, min and s to calendar
    // keywords and not wk; N1 §4.1.8: 1 week ~ 1 'wk', and N1 §6.1.1 makes
    // a calendar duration above the second unequal to a definite one.
    let observation = |code: &str| {
        json(&format!(
            r#"{{"resourceType": "Observation", "status": "final", "code": {{"text": "t"}},
                "valueQuantity": {{"value": 1, "system": "http://unitsofmeasure.org", "code": "{code}"}}}}"#
        ))
    };
    let weeks = observation("wk");
    let holds = |expression: &str, resource| truth(&eval(expression, resource).expect("evaluates"));
    assert_eq!(holds("value = 1 'wk'", &weeks), Some(true));
    assert_eq!(holds("value = 7 'd'", &weeks), Some(true));
    assert_eq!(holds("value = 1 week", &weeks), Some(false));
    assert_eq!(holds("value ~ 1 week", &weeks), Some(true));
    let days = observation("d");
    assert_eq!(holds("value = 1 day", &days), Some(true));
    assert_eq!(holds("value = 1 'd'", &days), Some(false));
}

#[test]
fn a_ucum_quantity_converts_and_a_calendar_year_stays_unequal_to_an_annum() {
    // FHIR R4 §2.9.1.3 and N1 §6.1.1.
    let observation = json(
        r#"{"resourceType": "Observation", "status": "final", "code": {"text": "w"},
            "valueQuantity": {"value": 185, "unit": "lbs", "system": "http://unitsofmeasure.org", "code": "[lb_av]"}}"#,
    );
    assert_eq!(
        truth(&eval("value = 185 '[lb_av]'", &observation).expect("evaluates")),
        Some(true)
    );
    assert_eq!(
        truth(&eval_none("1 year = 1 'a'").expect("evaluates")),
        Some(false)
    );
    assert_eq!(
        truth(&eval_none("1 year ~ 1 'a'").expect("evaluates")),
        Some(true)
    );
    // N1 §6.1.1: commensurable units compare, others are empty.
    assert_eq!(
        truth(&eval_none("4 'g' = 4000 'mg'").expect("evaluates")),
        Some(true)
    );
    assert_eq!(
        truth(&eval_none("4 'mg' = 4 'mL'").expect("evaluates")),
        None
    );
    assert_eq!(
        truth(&eval("value > 80 'kg'", &observation).expect("evaluates")),
        Some(true)
    );
}

#[test]
fn an_unknown_function_is_an_error() {
    assert!(matches!(
        eval_none("1.frobnicate()"),
        Err(EvalError::UnknownFunction { .. })
    ));
}

#[test]
fn an_undefined_variable_is_an_error() {
    // N1 §9: accessing an undefined environment variable is an error.
    assert!(matches!(
        eval_none("%nothing"),
        Err(EvalError::UnknownVariable { .. })
    ));
}

#[test]
fn fhir_variables_are_defined() {
    // FHIR R4 §2.9.1.7.
    assert_eq!(
        truth(
            &eval_none(
                "%`vs-administrative-gender` = 'http://hl7.org/fhir/ValueSet/administrative-gender'"
            )
            .expect("evaluates")
        ),
        Some(true)
    );
    assert_eq!(
        truth(&eval_none("%ucum = 'http://unitsofmeasure.org'").expect("evaluates")),
        Some(true)
    );
}

#[test]
fn a_quantity_has_a_decimal_value_and_a_string_unit() {
    // N1 §4.1.8: "the value component is defined as a Decimal, and the unit element is
    // represented as a String".
    let value = eval_none("(1 'g' + 1 'mg').value").expect("evaluates");
    assert_eq!(value, [Item::Decimal(rust_decimal::Decimal::from(1001))]);
    let unit = eval_none("(1 'g' + 1 'mg').unit").expect("evaluates");
    assert_eq!(unit, [Item::String(String::from("mg"))]);
    let keyword = eval_none("(3 days).unit").expect("evaluates");
    assert_eq!(keyword, [Item::String(String::from("days"))]);
}

#[test]
fn a_quantity_has_no_other_member() {
    // N1 §4.1.8 names a value and a unit, and no code.
    assert!(matches!(
        eval_none("(3 'mg').code"),
        Err(EvalError::UnknownElement { .. })
    ));
}

#[test]
fn a_quantity_literal_takes_a_value_past_the_integer_range() {
    // N1 §4.1.8: the value of a quantity literal is a Decimal.
    let value = eval_none("(999999999999 'mg').value").expect("evaluates");
    assert_eq!(
        value,
        [Item::Decimal(rust_decimal::Decimal::from(
            999_999_999_999_i64
        ))]
    );
}

#[test]
fn an_extension_on_a_primitive_child_makes_complex_values_unequal() {
    // N1 §6.1.1: complex values are equal when all child properties are, recursively, and
    // FHIR R4 §2.9.1.2 gives a primitive its extension children.
    let patient = json(
        r#"{
            "resourceType": "Patient",
            "name": [
                {"family": "Smith"},
                {"family": "Smith", "_family": {"extension": [{"url": "http://example.org/x", "valueString": "x"}]}},
                {"family": "Smith"}
            ]
        }"#,
    );
    assert_eq!(
        truth(&eval("name[0] = name[1]", &patient).expect("evaluates")),
        Some(false)
    );
    assert_eq!(
        truth(&eval("name[0] = name[2]", &patient).expect("evaluates")),
        Some(true)
    );
}

#[test]
fn primitive_children_of_different_types_are_unequal() {
    // N1 §6.1.1 with FHIR R4 §2.9.1.5: every primitive is an independent type.
    let patient = json(
        r#"{
            "resourceType": "Patient",
            "extension": [
                {"url": "http://example.org/x", "valueString": "x"},
                {"url": "http://example.org/x", "valueCode": "x"}
            ]
        }"#,
    );
    assert_eq!(
        truth(&eval("extension[0] = extension[1]", &patient).expect("evaluates")),
        Some(false)
    );
}
