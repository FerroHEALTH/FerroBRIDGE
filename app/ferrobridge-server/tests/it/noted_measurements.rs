// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Two volumes of one spirometry whose notes tell them apart, one before a drug and
//! one after it, written through the FHIR API.
//!
//! The one event of the record has one comment
//! (`openEHR-EHR-OBSERVATION.spirometry_result.v2`, `at0101`), so both would stand under
//! the words of the one. The write is refused by name, as is one whose note has no words.
//! The refusal is our own design. Every person and value here is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;

use ferrobridge_server::facade::programs;
use ferrobridge_server::mappings::shipped::Shipped;
use fhir_types::codec::Value;
use fhir_types::r4::schema::SCHEMAS;
use fhirconnect::engine::context::CallContext;
use fhirconnect::engine::kept::Weight;
use fhirconnect::engine::kept::unfit::unfit_alone;
use fhirconnect::engine::library::Library;
use fhirconnect::engine::seam::BundleReferences;
use fhirconnect::engine::seam::NoReferences;
use fhirconnect::engine::seam::Seams;
use fhirconnect::engine::traverse::defaults::Defaults;
use fhirconnect::engine::traverse::to_openehr;
use http::Method;
use http::StatusCode;
use serde_json::json;
use wiremock::Mock;
use wiremock::MockServer;
use wiremock::ResponseTemplate;
use wiremock::matchers;

use crate::facade::ehr_body;
use crate::facade_demographic_e2e::with_body;
use crate::facade_e2e::app;
use crate::facade_e2e::call;
use crate::facade_party_meaning::facade_of;
use crate::one_place::shipped_but;

/// The context of a spirometry report.
const CONTEXT: &str = "ferrobridge_spirometry_report.context";

/// The element the refusal names.
const NOTE: &str = "Observation.note";

/// An FEV1 of `litres` with the id `id` and the notes `note`.
fn fev1(id: &str, litres: f64, note: &serde_json::Value) -> serde_json::Value {
    let mut volume = json!({
        "resourceType": "Observation",
        "id": id,
        "status": "final",
        "code": {
            "coding": [{"system": "http://loinc.org", "code": "20150-9"}],
            "text": "FEV1"
        },
        "valueQuantity": {
            "value": litres,
            "unit": "L",
            "system": "http://unitsofmeasure.org",
            "code": "L"
        }
    });
    if !note.is_null() {
        volume["note"] = note.clone();
    }
    volume
}

/// The report of a spirometry whose results are `references`.
fn report(references: [&str; 2]) -> serde_json::Value {
    json!({
        "resourceType": "DiagnosticReport",
        "meta": {"profile": ["https://ferrobridge.eu/fhir/StructureDefinition/spirometry-report"]},
        "status": "final",
        "code": {"coding": [{"system": "http://loinc.org", "code": "18759-1"}]},
        "subject": {"identifier": {
            "system": "http://example.org/fhir/sid/ferrobridge-subject",
            "value": "synthetic-subject-0001"
        }},
        "effectiveDateTime": "2026-11-20T08:30:00Z",
        "conclusion": "Synthetic reversible obstruction.",
        "result": references.map(|reference| json!({"reference": reference}))
    })
}

/// The notes of two volumes, and whether the record can hold both volumes with them.
fn noted() -> [(serde_json::Value, serde_json::Value, bool); 5] {
    let after = json!([{"text": "Post bronchodilator"}]);
    let wordless = json!([{"_text": {"extension": [{
        "url": "http://hl7.org/fhir/StructureDefinition/data-absent-reason",
        "valueCode": "masked"
    }]}}]);
    [
        (json!(null), after.clone(), false),
        (json!([{"text": "Baseline"}]), after.clone(), false),
        (wordless.clone(), wordless, false),
        (after.clone(), after, true),
        (json!(null), json!(null), true),
    ]
}

/// Whether an error of `outcome` names the note.
fn refuses_the_note(outcome: &serde_json::Value) -> bool {
    outcome["issue"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|issue| issue["severity"] == "error" && issue["expression"][0] == NOTE)
}

#[tokio::test]
async fn a_report_whose_volumes_would_share_a_note_is_refused_by_name() -> Result<(), Box<dyn Error>>
{
    let cdr = MockServer::start().await;
    Mock::given(matchers::method("GET"))
        .and(matchers::path("/ehr"))
        .respond_with(ResponseTemplate::new(200).set_body_string(ehr_body()))
        .mount(&cdr)
        .await;
    let set = Shipped::named("test-report").ok_or("the set ships")?;
    let facade = facade_of(&programs::read_sets(&[set], None)?, &cdr.uri(), &cdr).await?;
    for (one, other, stands) in noted() {
        let mut body = report(["#before", "#after"]);
        body["contained"] = json!([fev1("before", 2.1, &one), fev1("after", 2.9, &other)]);
        let at = "/fhir/DiagnosticReport/$validate";
        let judged = call(app(&facade), with_body(Method::POST, at, &body, None)?).await?;
        assert_eq!(StatusCode::OK, judged.0, "{one}, {other}: {}", judged.1);
        assert_eq!(
            !stands,
            refuses_the_note(&judged.1),
            "{one}, {other}: {}",
            judged.1
        );
        if stands {
            continue;
        }
        let write = with_body(Method::POST, "/fhir/DiagnosticReport", &body, None)?;
        let written = call(app(&facade), write).await?;
        assert_eq!(
            StatusCode::UNPROCESSABLE_ENTITY,
            written.0,
            "{one}, {other}: {}",
            written.1
        );
        assert!(refuses_the_note(&written.1), "{}", written.1);
        assert!(
            !written.1.to_string().contains("bronchodilator"),
            "no value is repeated: {}",
            written.1
        );
    }
    let asked = cdr.received_    // The patient is looked up at the PIX manager with a POST, on the same stub.
    assert!(
        asked
            .iter()
            .all(|request| request.method == Method::GET
                || request.url.path() == "/pix/Patient/$ihe-pix"),
s().await.unwrap_or_default();
    assert!(
        asked.iter().all(|request| request.method == Method::GET),
        "nothing is written: {asked:?}"
    );
    Ok(())
}

// NOTE: R4 bundle.html#references: a transaction holds the results as entries of their own, which the
// report names by their `fullUrl`.
#[tokio::test]
async fn the_volumes_a_report_refers_to_are_judged_as_those_it_contains()
-> Result<(), Box<dyn Error>> {
    let urls = [
        "urn:uuid:5b0c3f7e-0000-4000-8000-0000000033d1",
        "urn:uuid:5b0c3f7e-0000-4000-8000-0000000033d2",
    ];
    let programs = shipped_but("laboratory").await?;
    let program = programs
        .programs()
        .iter()
        .find(|program| program.context().as_str() == CONTEXT)
        .ok_or("the spirometry context is shipped")?;
    let index = programs
        .template(program.template().id())
        .ok_or("the template of the context is loaded")?;
    let document = Value::from_serde_json(report(urls));
    for (one, other, stands) in noted() {
        let held = urls
            .into_iter()
            .zip([fev1("before", 2.1, &one), fev1("after", 2.9, &other)])
            .map(|(url, volume)| (Some(String::from(url)), Value::from_serde_json(volume)))
            .collect();
        let references = BundleReferences::new(held, &NoReferences);
        let built = to_openehr(
            program,
            &SCHEMAS,
            index,
            &document,
            &Seams::default()
                .with_functions(&Library)
                .with_references(&references),
            &Defaults::at("2026-12-01T09:00:00Z")
                .with_composer("FerroBRIDGE")
                .with_language("en")
                .with_territory("NL"),
            &CallContext::new(),
        )?;
        let unfit = unfit_alone(
            &document,
            &references,
            (built.arrived(), built.reads()),
            index,
        );
        let named: Vec<(&str, Weight)> = unfit
            .iter()
            .map(|missing| (missing.path(), missing.weight()))
            .collect();
        let expected: &[(&str, Weight)] = if stands {
            &[]
        } else {
            &[(NOTE, Weight::Meaning)]
        };
        assert_eq!(expected, named, "{one}, {other}");
    }
    Ok(())
}
