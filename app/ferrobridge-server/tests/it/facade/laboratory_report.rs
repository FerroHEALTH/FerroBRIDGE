// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A laboratory report of the shipped `laboratory` set goes out inside its
//! document, whose context takes the place of the report's own (#3090), and
//! still says what the report says.
//!
//! Every person, number and result here is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;

use axum::body::Body;
use ferrobridge_server::cdr::ids::EhrId;
use ferrobridge_server::identity::PersonId;
use ferrobridge_server::identity::store::Store as _;
use http::{Request, StatusCode, header};
use serde_json::{Value, json};

use super::outbound::{put, sent};
use super::stub::{mount_create, mount_ehr};
use super::{EHR_ID, VERSION_ONE, call, harness_built, settings};
use crate::operations::hl7v2_laboratory::{bundle, quantity, result};
use crate::operations::laboratory::{PROJECT, map_report};

#[tokio::test]
async fn a_report_goes_out_with_the_number_of_its_order() -> Result<(), Box<dyn Error>> {
    let order = json!([{"type": "ServiceRequest", "identifier": {
        "system": "http://example.org/fhir/sid/ferrobridge-lab-orders",
        "value": "ORD-1"
    }}]);
    let lipids = json!({"coding": [{
        "system": "http://loinc.org",
        "code": "24331-1",
        "display": "Lipid panel - Serum or Plasma"
    }]});
    let cholesterol = json!({
        "effectiveDateTime": "2026-09-30T08:15:00+02:00",
        "valueQuantity": quantity(182.0, "mg/dL")
    });
    let more = json!({
        "meta": {"profile": ["http://hl7.eu/fhir/laboratory/StructureDefinition/DiagnosticReport-eu-lab"]},
        "identifier": [{"value": "synthetic-report-0004"}],
        "basedOn": order,
        "code": lipids
    });
    let received = bundle(&[result("2093-3", "Cholesterol", cholesterol)], more, &[]);
    let stored = map_report(&received)??.composition;

    let harness = harness_built(PROJECT, settings(), None).await;
    harness
        .store
        .record_ehr(
            &PersonId::new("http://example.org/fhir", "p-1")?,
            &EhrId::new(EHR_ID)?,
        )
        .await?;
    let Some(sent) = sent(harness, &stored).await? else {
        return Ok(());
    };
    assert_eq!(1, put(&sent, "Composition").len(), "the document: {sent}");
    let reports = put(&sent, "DiagnosticReport");
    let [report] = reports.as_slice() else {
        return Err(format!("{} reports, not one: {sent}", reports.len()).into());
    };
    assert_eq!(order, report["basedOn"], "{report}");
    assert_eq!(
        lipids["coding"][0]["code"],
        report["code"]["coding"][0]["code"]
    );
    assert_eq!("synthetic-report-0004", report["identifier"][0]["value"]);
    Ok(())
}

/// The time each report of these cases states.
const OF_THE_REPORT: &str = "2026-09-30T08:15:00+02:00";

/// The time a result states that is another one.
const OF_A_RESULT: &str = "2026-09-29T07:00:00+02:00";

/// Writes a report of [`OF_THE_REPORT`] that contains a result at each of `times`, and returns the
/// answer with the times of the events that are committed, none when nothing is.
async fn written(
    times: &[Option<&str>],
) -> Result<(StatusCode, String, Vec<Value>), Box<dyn Error>> {
    let at = |time: Option<&str>| {
        let results: Vec<Value> = (0..)
            .zip(times)
            .map(|(place, own)| {
                let mut one = result(
                    ["2093-3", "2085-9"][place % 2],
                    "Synthetic analyte",
                    json!({"valueQuantity": quantity(182.0, "mg/dL")}),
                );
                if let Some(time) = time.or(*own) {
                    one["effectiveDateTime"] = json!(time);
                }
                one
            })
            .collect();
        let profile = json!({"profile": ["http://hl7.eu/fhir/laboratory/StructureDefinition/DiagnosticReport-eu-lab"]});
        let lipids = json!({"coding": [{"system": "http://loinc.org", "code": "24331-1",
            "display": "Lipid panel - Serum or Plasma"}]});
        let more = json!({"meta": profile, "code": lipids,
            "identifier": [{"value": "synthetic-report-0005"}], "effectiveDateTime": time.unwrap_or(OF_THE_REPORT)});
        (bundle(&results, more, &[]), results)
    };
    let harness = harness_built(PROJECT, settings(), None).await;
    mount_ehr(&harness.cdr).await;
    let answered = map_report(&at(Some(OF_THE_REPORT)).0)??.composition;
    mount_create(&harness.cdr, VERSION_ONE, &answered).await;
    let (sent, results) = at(None);
    let mut report = sent["entry"][0]["resource"].clone();
    report["subject"] = json!({"identifier": {
        "system": "http://example.org/fhir/sid/ferrobridge-subject",
        "value": "synthetic-subject-0001"
    }});
    let mut contained = Vec::new();
    for (place, mut one) in (0..).zip(results) {
        one["id"] = json!(format!("result-{place}"));
        one["subject"] = report["subject"].clone();
        report["result"][place] = json!({"reference": format!("#result-{place}")});
        contained.push(one);
    }
    report["contained"] = Value::Array(contained);
    let request = Request::post("/fhir/DiagnosticReport")
        .header("prefer", "return=OperationOutcome")
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .body(Body::from(report.to_string()))?;
    let (status, body) = call(harness.app(), request).await?;
    let path = format!("/ehr/{EHR_ID}/composition");
    let committed = harness.sent("POST", &path).await;
    let events = committed
        .as_ref()
        .map(|one| &one["content"][0]["data"]["events"]);
    let events = events.and_then(Value::as_array).into_iter().flatten();
    let times = events.map(|event| event["time"]["value"].clone()).collect();
    Ok((status, body.to_string(), times))
}

/// The event of a report has one time, and that of a value is the one its result states, as for a
/// report that is sent in a Bundle (#3694, #3741). That it wins is our own design.
#[tokio::test]
async fn a_report_that_contains_results_of_another_time_is_stored_at_theirs()
-> Result<(), Box<dyn Error>> {
    let (status, body, times) = written(&[Some(OF_A_RESULT); 2]).await?;
    assert_eq!(StatusCode::CREATED, status, "{body}");
    assert_eq!(vec![json!(OF_A_RESULT)], times, "{body}");
    assert!(
        body.contains("DiagnosticReport.effective"),
        "the time that is not stored is told: {body}"
    );
    Ok(())
}

#[tokio::test]
async fn a_result_of_another_time_than_the_ones_beside_it_is_refused() -> Result<(), Box<dyn Error>>
{
    for times in [
        [Some(OF_A_RESULT), Some(OF_THE_REPORT)],
        [Some(OF_A_RESULT), None],
    ] {
        let (status, body, stored) = written(&times).await?;
        assert_eq!(
            StatusCode::UNPROCESSABLE_ENTITY,
            status,
            "{times:?}: {body}"
        );
        assert!(stored.is_empty(), "nothing is stored: {stored:?}");
    }
    Ok(())
}

#[tokio::test]
async fn a_result_that_states_no_time_has_the_time_of_its_report() -> Result<(), Box<dyn Error>> {
    let (status, body, times) = written(&[Some(OF_THE_REPORT), None]).await?;
    assert_eq!(StatusCode::CREATED, status, "{body}");
    assert_eq!(vec![json!(OF_THE_REPORT)], times, "{body}");
    Ok(())
}
