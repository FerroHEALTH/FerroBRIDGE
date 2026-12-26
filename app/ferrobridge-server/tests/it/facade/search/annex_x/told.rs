// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the sender of a resource is told was lost: what the record does not
//! hold, and never what another row of the mapping stored (#3343).

use std::error::Error;

use axum::body::Body;
use http::Request;
use http::StatusCode;
use http::header;

use super::Group;
use super::annex_x;
use super::ensure;
use super::group_named;
use super::groups::diagnostic_report;
use crate::facade::call;

/// Returns the issues of the dry run of `group`'s resource that are more than
/// information.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(super) async fn told(group: &Group) -> Result<Vec<serde_json::Value>, Box<dyn Error>> {
    let harness = annex_x().await?;
    let mut resource = group.resource.clone();
    resource["meta"] = serde_json::json!({ "profile": [group.profile] });
    let (status, body) = call(
        harness.app(),
        Request::post(format!("/fhir/{}/$validate", group.resource_type))
            .header(header::CONTENT_TYPE, "application/fhir+json")
            .body(Body::from(resource.to_string()))?,
    )
    .await?;
    ensure(status == StatusCode::OK, || {
        format!("the dry run answered {status}: {body}")
    })?;
    Ok(body["issue"]
        .as_array()
        .ok_or("the issues")?
        .iter()
        .filter(|issue| issue["severity"] != "information")
        .cloned()
        .collect())
}

#[tokio::test]
async fn an_ordinary_medicine_and_an_ordinary_report_are_answered_with_no_warning()
-> Result<(), Box<dyn Error>> {
    let mut report = diagnostic_report();
    // TODO(#3164): the system of the identifier comes back.
    report.resource["identifier"][0]
        .as_object_mut()
        .ok_or("the identifier")?
        .remove("system");
    for group in [group_named("EHDSMedicationUse")?, report] {
        let told = told(&group).await?;
        assert!(told.is_empty(), "{}: {told:#?}", group.name);
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn what_a_dosage_loses_is_told_by_its_element_and_its_text_is_not()
-> Result<(), Box<dyn Error>> {
    let lost = serde_json::json!({
        "text": "One tablet twice a day",
        "patientInstruction": "With a glass of water"
    });
    let kept = serde_json::json!({ "text": "Then one tablet a day" });
    for (place, dosage) in [
        (0, serde_json::json!([lost, kept])),
        (1, serde_json::json!([kept, lost])),
    ] {
        let mut group = group_named("EHDSMedicationUse")?;
        group.resource["dosage"] = dosage;
        let named: Vec<String> = told(&group)
            .await?
            .iter()
            .filter_map(|issue| issue["expression"][0].as_str().map(str::to_owned))
            .collect();
        assert_eq!(
            vec![format!(
                "MedicationStatement.dosage[{place}].patientInstruction"
            )],
            named
        );
    }
    Ok(())
}
