// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the sender of a resource is told was lost: what the record does not
//! hold, and never what another row of the mapping stored (#3343).

use std::error::Error;
use std::sync::Arc;

use axum::body::Body;
use http::Request;
use http::StatusCode;
use http::header;
use wiremock::Mock;
use wiremock::MockServer;
use wiremock::ResponseTemplate;
use wiremock::matchers;

use super::Group;
use super::annex_x;
use super::composition_of;
use super::ensure;
use super::group_named;
use super::groups::diagnostic_report;
use super::serve;
use crate::facade::Harness;
use crate::facade::call;
use crate::facade::references::allowing;

/// Returns the issues of the dry run of `group`'s resource that are more than
/// information.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(super) async fn told(group: &Group) -> Result<Vec<serde_json::Value>, Box<dyn Error>> {
    told_by(&annex_x().await?, group).await
}

/// Returns what [`told`] does, asked of `harness`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn told_by(
    harness: &Harness,
    group: &Group,
) -> Result<Vec<serde_json::Value>, Box<dyn Error>> {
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
    // The record has no place for the system, and the answer names it (`written`).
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
async fn an_instruction_beside_the_text_of_a_dosage_is_stored_with_it() -> Result<(), Box<dyn Error>>
{
    let instructed = serde_json::json!({
        "text": "One tablet twice a day",
        "patientInstruction": "With a glass of water"
    });
    let plain = serde_json::json!({ "text": "Then one tablet a day" });
    let (first, second) = (
        "One tablet twice a day; With a glass of water",
        "Then one tablet a day",
    );
    for (dosage, text) in [
        (
            serde_json::json!([instructed, plain]),
            format!("{first}\n{second}"),
        ),
        (
            serde_json::json!([plain, instructed]),
            format!("{second}\n{first}"),
        ),
    ] {
        let mut group = group_named("EHDSMedicationUse")?;
        group.resource["dosage"] = dosage;
        let named = told(&group).await?;
        assert!(named.is_empty(), "nothing of it is lost: {named:#?}");
        let read = serve(&group).await?;
        assert_eq!(text, read["dosage"][0]["text"], "{read}");
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_condition_lost_of_a_fetched_specimen_is_told() -> Result<(), Box<dyn Error>> {
    let mut group = diagnostic_report();
    let contained = group.resource["contained"]
        .as_array_mut()
        .ok_or("the contained")?;
    let mut specimen = contained.remove(0);
    // The codes are of HL7 table 0493, the value set the template binds the node to.
    let condition = |code: &str, display: &str| {
        serde_json::json!({ "coding": [{
            "system": "http://terminology.hl7.org/CodeSystem/v2-0493",
            "code": code,
            "display": display
        }]})
    };
    specimen["condition"] =
        serde_json::json!([condition("CLOT", "Clotted"), condition("HEM", "Hemolyzed")]);
    let sender = MockServer::start().await;
    Mock::given(matchers::method("GET"))
        .and(matchers::path("/fhir/Specimen/serum"))
        .respond_with(ResponseTemplate::new(200).set_body_json(specimen))
        .mount(&sender)
        .await;
    let base = format!("{}/fhir", sender.uri());
    group.resource["specimen"][0]["reference"] = format!("{base}/Specimen/serum").into();
    let Harness { cdr, store, facade } = annex_x().await?;
    let facade = Arc::into_inner(facade).ok_or("the harness alone holds the facade")?;
    let harness = Harness {
        cdr,
        store,
        facade: Arc::new(facade.with_references(allowing(&base, 2))),
    };
    let told = told_by(&harness, &group).await?;
    assert!(
        told.iter().all(|issue| issue["severity"] != "error"),
        "the last condition is stored: {told:#?}"
    );
    assert!(
        told.iter().any(|issue| {
            issue["severity"] == "warning"
                && issue["expression"][0]
                    .as_str()
                    .is_some_and(|path| path.starts_with("Specimen.condition"))
        }),
        "one of the two conditions is lost: {told:#?}"
    );
    Ok(())
}

/// The words of the record have no place for an extension of a dosage, so the
/// sender is told which dosage held it.
#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn an_extension_of_a_dosage_is_told_by_its_place() -> Result<(), Box<dyn Error>> {
    let extended = serde_json::json!({
        "text": "One tablet twice a day",
        "extension": [{ "url": "https://example.org/fhir/note", "valueString": "synthetic" }]
    });
    let plain = serde_json::json!({ "text": "Then one tablet a day" });
    for (place, dosage) in [
        (0, serde_json::json!([extended, plain])),
        (1, serde_json::json!([plain, extended])),
    ] {
        let mut group = group_named("EHDSMedicationUse")?;
        group.resource["dosage"] = dosage;
        let named: Vec<String> = told(&group)
            .await?
            .iter()
            .map(|issue| {
                issue["expression"][0]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned()
            })
            .collect();
        let lost = format!("MedicationStatement.dosage[{place}].extension[0]");
        assert!(
            !named.is_empty() && named.iter().all(|path| path.starts_with(&lost)),
            "{lost}: {named:?}"
        );
    }
    Ok(())
}

/// CKM `problem_qualifier.v2` has no status for a diagnosis that is only
/// considered, and without one the record would hold it as established.
#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_differential_diagnosis_is_refused() -> Result<(), Box<dyn Error>> {
    let mut group = group_named("EHDSCondition")?;
    group.resource["verificationStatus"] = serde_json::json!({ "coding": [{
        "system": "http://terminology.hl7.org/CodeSystem/condition-ver-status",
        "code": "differential"
    }] });
    let told = told(&group).await?;
    assert!(
        told.iter().any(|issue| issue["severity"] == "error"
            && issue.to_string().contains("Condition.verificationStatus")),
        "{told:#?}"
    );
    Ok(())
}

/// R4 `MedicationStatement.basedOn` may name a care plan as well as an order, and
/// only the identifier of an order is the number of one (#3415).
#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn the_number_of_an_order_is_stored_and_that_of_a_care_plan_is_told()
-> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    for (kind, is_order) in [
        (Some("MedicationRequest"), true),
        (Some("CarePlan"), false),
        (None, false),
    ] {
        let mut based_on = serde_json::json!({ "identifier": {
            "system": "http://example.org/fhir/sid/synthetic", "value": "SYN-7"
        } });
        if let Some(kind) = kind {
            based_on["type"] = kind.into();
        }
        let mut group = group_named("EHDSMedicationUse")?;
        group.resource["basedOn"] = serde_json::json!([based_on]);
        let composition = composition_of(&harness, &group);
        assert_eq!(
            is_order,
            composition["content"].to_string().contains("SYN-7"),
            "{kind:?}: {composition}"
        );
        let told = told_by(&harness, &group).await?;
        let is_told = told.iter().any(|issue| {
            issue["expression"][0]
                .as_str()
                .is_some_and(|path| path.starts_with("MedicationStatement.basedOn"))
        });
        assert_eq!(!is_order, is_told, "{kind:?}: {told:#?}");
    }
    Ok(())
}
