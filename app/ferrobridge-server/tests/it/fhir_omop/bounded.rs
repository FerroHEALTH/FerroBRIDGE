// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A result with a `Quantity.comparator`, such as "< 5 mg/L", through
//! `etl fhir` into PostgreSQL, behind the `FERROBRIDGE_E2E` gate: it never
//! reads as an exact number (OMOP CDM v5.4 `measurement.operator_concept_id`).

#![expect(
    clippy::disallowed_types,
    reason = "the resources are FHIR JSON written for the case"
)]

use std::error::Error;

use ferrobridge_server::etl::fhir_omop::guide::Guide;
use ferrobridge_server::etl::fhir_omop::run;
use ferrobridge_server::etl::mapper::CdmVocabulary;
use ferrobridge_testkit::containers;
use omop_cdm::vocabulary::ConceptResolver;
use omop_cdm::writer::input::RunId;
use serde_json::{Value, json};

use super::load::{EXTRACTED, cdm, settings};
use super::values::Package;
use crate::structuremap::omop_guide::patched;

/// The comparators FHIR R4 admits.
const COMPARATORS: [&str; 4] = ["<", "<=", ">=", ">"];

/// A synthetic `Observation` of `category` with `code`, of 5 mg/dL bounded by
/// `comparator`.
pub(super) fn observation(id: &str, (category, code): (&str, &str), comparator: &str) -> Value {
    json!({
        "resourceType": "Observation", "id": id, "status": "final",
        "category": [{"coding": [{
            "system": "http://terminology.hl7.org/CodeSystem/observation-category",
            "code": category}]}],
        "code": {"coding": [{"system": "http://loinc.org", "code": code}]},
        "subject": {"reference": "Patient/p-1"},
        "effectiveDateTime": "2026-10-01T09:00:00Z",
        "valueQuantity": {"value": 5, "comparator": comparator, "unit": "mg/dL",
                          "system": "http://unitsofmeasure.org", "code": "mg/dL"}
    })
}

#[tokio::test]
async fn a_bounded_result_is_never_an_exact_number() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let mut database = cdm().await?;
    let concepts = CdmVocabulary::new(ConceptResolver::new(database.pool.clone()));
    let scratch = tempfile::tempdir()?;
    let guide = Guide::load(&patched(scratch.path())?)?;
    let mut input = vec![
        json!({"resourceType": "Patient", "id": "p-1", "gender": "female",
                                "birthDate": "1970-03-14"}),
    ];
    for (index, comparator) in COMPARATORS.into_iter().enumerate() {
        for (kind, coded) in [
            ("m", ("laboratory", "2339-0")),
            ("e", ("exam", "2339-0")),
            ("o", ("exam", "9843-4")),
        ] {
            input.push(observation(&format!("{kind}-{index}"), coded, comparator));
        }
    }
    let report = run(
        &input,
        &guide,
        (&concepts, &Package::load()?),
        (&settings()?, EXTRACTED),
        &mut database.writer,
        &RunId::new("bounded")?,
    )
    .await?;
    // One row of the laboratory map and one the domain of its code moved there.
    let mut expected: Vec<String> = [COMPARATORS, COMPARATORS]
        .concat()
        .into_iter()
        .map(String::from)
        .collect();
    expected.sort();
    let operators: Vec<String> = sqlx::query_scalar(
        "SELECT c.concept_name::text FROM measurement m
         JOIN concept c ON c.concept_id = m.operator_concept_id
         WHERE m.value_as_number = 5 AND c.domain_id = 'Meas Value Operator'
         ORDER BY c.concept_name COLLATE \"C\"",
    )
    .fetch_all(database.pool.pool())
    .await?;
    assert_eq!(expected, operators, "{report}");
    let texts: Vec<String> = sqlx::query_scalar(
        "SELECT value_as_string::text FROM observation WHERE value_as_number IS NULL
         ORDER BY value_as_string COLLATE \"C\"",
    )
    .fetch_all(database.pool.pool())
    .await?;
    let mut written: Vec<String> = COMPARATORS.map(|bound| format!("{bound}5")).to_vec();
    written.sort();
    assert_eq!(written, texts, "{report}");
    database.pool.pool().close().await;
    Ok(())
}
