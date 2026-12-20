// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The test pages' fixture, after the canvas: two saved test cases, the
//! vital signs template's example, and what each direction answers. Every
//! value is synthetic and every name invented.

use std::collections::BTreeMap;

use ferrobridge_operator_api::operator::Program;
use ferrobridge_operator_api::samples::{
    Cell, DryRun, Issue, Outcome, Referenced, Refusal, Row, Table,
};
use ferrobridge_operator_api::test_cases::{Direction, Summary, TestCases};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// The template every test maps through.
const TEMPLATE: &str = "acme.vital_signs.v1";

/// The profile the validation runs against.
const PROFILE: &str = "https://fhir.acme.example/StructureDefinition/acme-patient";

/// A synthetic body temperature composition.
const COMPOSITION: &str = r#"{"_type":"COMPOSITION","name":{"_type":"DV_TEXT","value":"Vital signs"},"archetype_node_id":"openEHR-EHR-COMPOSITION.encounter.v1","content":[{"_type":"OBSERVATION","archetype_node_id":"openEHR-EHR-OBSERVATION.body_temperature.v2","data":{"events":[{"time":{"value":"2026-12-18T08:10:00Z"},"data":{"items":[{"value":{"_type":"DV_QUANTITY","magnitude":38.4,"units":"Cel"}}]}}]}}]}"#;

/// The Bundle the case of the vital signs expects.
const EXPECTED: &str = r#"{"resourceType":"Bundle","type":"collection","entry":[{"resource":{"resourceType":"Observation","status":"final","code":{"coding":[{"system":"http://loinc.org","code":"8310-5"}]},"effectiveDateTime":"2026-12-18T08:10:00Z","valueQuantity":{"value":38.4,"unit":"°C","code":"Cel"}}}]}"#;

/// The Bundle `$tofhir` answers for the composition.
const BUNDLE: &str = r#"{"resourceType":"Bundle","type":"collection","entry":[{"resource":{"resourceType":"Observation","status":"final","code":{"coding":[{"system":"http://loinc.org","code":"8310-5"}]},"effectiveDateTime":"2026-12-18T08:10:00Z","valueQuantity":{"value":38.4,"unit":"Cel","code":"Cel","system":"http://unitsofmeasure.org"}}}]}"#;

/// The FLAT composition `$toopenehr` answers.
const FLAT: &str = r#"{"acme.vital_signs.v1/pulse/any_event:0/time":"2026-12-18T08:10:00Z","acme.vital_signs.v1/pulse/any_event:0/rate|magnitude":72,"acme.vital_signs.v1/pulse/any_event:0/rate|unit":"/min","acme.vital_signs.v1/language|code":"en","acme.vital_signs.v1/territory|code":"NL"}"#;

/// The saved cases: id, name, direction, sample and expected output.
const CASES: [(&str, &str, Direction, &str, &str); 2] = [
    (
        "c-101",
        "Fever in Celsius",
        Direction::ToFhir,
        COMPOSITION,
        EXPECTED,
    ),
    (
        "c-102",
        "Fever without unit",
        Direction::ToOmop,
        COMPOSITION,
        r#"{"template":"acme.vital_signs.v1","tables":[],"refusals":[]}"#,
    ),
];

/// The contexts of the running load, whose profiles the validation offers.
pub(super) fn contexts() -> Vec<Program> {
    vec![Program {
        context: String::from("patient"),
        file: Some(String::from("fhirconnect/patient.context.yml")),
        template: String::from("acme.demographics.v1"),
        profile: PROFILE.to_owned(),
        profile_version: String::from("1.0.0"),
        resource_type: String::from("Patient"),
        models: Vec::new(),
        search: None,
    }]
}

/// The dry run of the composition: its measurement row and the unit the
/// OMOCL file needs and the sample lacks.
fn dry_run() -> DryRun {
    let value = |text: &str| Cell::Value(text.to_owned());
    let cells: BTreeMap<String, Cell> = [
        ("measurement_concept_id", value("3020891")),
        ("measurement_datetime", value("2026-12-18 08:10:00")),
        ("value_as_number", value("38.4")),
        ("measurement_type_concept_id", value("32817")),
        ("person_id", Cell::Reference(Referenced::Person)),
        ("visit_occurrence_id", Cell::Reference(Referenced::Visit)),
    ]
    .into_iter()
    .map(|(column, cell)| (column.to_owned(), cell))
    .collect();
    DryRun {
        template: TEMPLATE.to_owned(),
        tables: vec![Table {
            table: String::from("measurement"),
            rows: vec![Row {
                mapping: String::from("body_temperature"),
                cells,
            }],
        }],
        refusals: vec![Refusal {
            mapping: Some(String::from("body_temperature")),
            table: Some(String::from("measurement")),
            column: Some(String::from("unit_concept_id")),
            element: None,
            reason: String::from(
                "required-column: unit_concept_id is required, and the sample has no unit, so the row is refused",
            ),
        }],
    }
}

/// The validation's answer: one issue of each severity.
fn outcome() -> Outcome {
    let issue = |severity: &str, expression: &str, diagnostics: &str| Issue {
        severity: severity.to_owned(),
        code: String::from("invalid"),
        diagnostics: Some(diagnostics.to_owned()),
        expression: vec![expression.to_owned()],
    };
    Outcome {
        resource_type: String::from("OperationOutcome"),
        issue: vec![
            issue(
                "error",
                "Patient.birthDate",
                "The value 1970-13-01 is no valid date: there is no month 13.",
            ),
            issue(
                "warning",
                "Patient.identifier[0].system",
                "The identifier system is not one the profile names.",
            ),
            issue(
                "information",
                "Patient.name",
                "The profile expects a name; none is given.",
            ),
        ],
    }
}

/// The dry run as the JSON text the bridge sends.
#[expect(
    clippy::expect_used,
    reason = "a dry run of plain strings and maps always serializes"
)]
fn dry_run_text() -> String {
    serde_json::to_string(&dry_run()).expect("the dry run should serialize")
}

/// Mounts the test pages' answers on `bridge`.
pub(super) async fn mount(bridge: &MockServer) {
    let summaries = TestCases {
        cases: CASES
            .iter()
            .map(|&(id, name, direction, _, _)| Summary {
                id: id.to_owned(),
                name: name.to_owned(),
                direction,
                target: TEMPLATE.to_owned(),
                author: String::from("sam.example"),
                created: String::from("2026-12-18T09:00:00Z"),
            })
            .collect(),
    };
    let dry_run = dry_run_text();
    let mut answers = vec![
        (
            "GET",
            String::from("/operator/test-cases"),
            ResponseTemplate::new(200).set_body_json(&summaries),
        ),
        (
            "GET",
            format!("/operator/templates/{TEMPLATE}/example"),
            ResponseTemplate::new(200).set_body_raw(COMPOSITION, "application/json"),
        ),
        (
            "POST",
            String::from("/fhir/tofhir"),
            ResponseTemplate::new(200).set_body_raw(BUNDLE, "application/fhir+json"),
        ),
        (
            "POST",
            String::from("/fhir/toopenehr"),
            ResponseTemplate::new(200).set_body_raw(FLAT, "application/openehr+json"),
        ),
        (
            "POST",
            String::from("/operator/omop/transform"),
            ResponseTemplate::new(200).set_body_raw(dry_run.clone(), "application/json"),
        ),
        (
            "POST",
            String::from("/operator/validate"),
            ResponseTemplate::new(200).set_body_json(outcome()),
        ),
        (
            "POST",
            String::from("/operator/test-cases"),
            ResponseTemplate::new(201).set_body_json(summaries.cases.first()),
        ),
    ];
    for &(id, name, direction, sample, expected) in &CASES {
        let output = if direction == Direction::ToOmop {
            dry_run.as_str()
        } else {
            BUNDLE
        };
        answers.push((
            "GET",
            format!("/operator/test-cases/{id}"),
            ResponseTemplate::new(200).set_body_raw(
                format!(
                    r#"{{"id":"{id}","name":"{name}","direction":"{}","target":"{TEMPLATE}","author":"sam.example","created":"2026-12-18T09:00:00Z","sample":{sample},"expected":{expected}}}"#,
                    direction.as_str()
                ),
                "application/json",
            ),
        ));
        answers.push((
            "DELETE",
            format!("/operator/test-cases/{id}"),
            ResponseTemplate::new(204),
        ));
        answers.push((
            "POST",
            format!("/operator/test-cases/{id}/run"),
            ResponseTemplate::new(200).set_body_raw(
                format!(r#"{{"output":{output},"matches":false}}"#),
                "application/json",
            ),
        ));
    }
    for (verb, at, answer) in answers {
        Mock::given(method(verb))
            .and(path(at.as_str()))
            .respond_with(answer)
            .mount(bridge)
            .await;
    }
}
