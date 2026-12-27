// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The deletion of a patient whom the state store does not know and who names no
//! health record: only the patient index can say whether there is one (#3268).

use std::error::Error;

use http::Method;
use http::StatusCode;
use serde_json::json;
use wiremock::Mock;
use wiremock::ResponseTemplate;
use wiremock::matchers;

use crate::facade_demographic_e2e::with_body;
use crate::facade_e2e::app;
use crate::facade_e2e::call;
use crate::facade_party_meaning::PARTY;
use crate::facade_party_update::holding;
use crate::facade_party_update::standing;
use crate::support::PIX_PATH;
use crate::support::PSEUDONYM_DOMAIN;

/// [`standing`] without the reference to a health record, its number in `domain`.
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
fn unrecorded(domain: &str) -> Option<serde_json::Value> {
    let mut person = standing();
    let items = person["details"]["items"].as_array_mut()?;
    items.retain(|item| item["archetype_node_id"] != "id36");
    items.first_mut()?["value"]["issuer"] = json!(domain);
    Some(person)
}

/// The patient index's refusal `status` with an issue `code`.
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
fn refusal(status: u16, code: &str) -> ResponseTemplate {
    let outcome = json!({
        "resourceType": "OperationOutcome",
        "issue": [{"severity": "error", "code": code}]
    });
    ResponseTemplate::new(status).set_body_raw(outcome.to_string(), "application/fhir+json")
}

/// The patient index's answer that the patient has two pseudonyms and which is
/// theirs now is not said.
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
fn two() -> ResponseTemplate {
    let pseudonym = |value: &str| {
        json!({
            "name": "targetIdentifier",
            "valueIdentifier": {"system": PSEUDONYM_DOMAIN, "value": value}
        })
    };
    let answer = json!({
        "resourceType": "Parameters",
        "parameter": [pseudonym("one"), pseudonym("other")]
    });
    ResponseTemplate::new(200).set_body_raw(answer.to_string(), "application/fhir+json")
}

#[tokio::test]
async fn a_patient_is_deleted_only_when_no_record_can_exist() -> Result<(), Box<dyn Error>> {
    let known = crate::support::PATIENT_SYSTEM;
    for (case, domain, index, expected) in [
        (
            "the index does not say who the patient is",
            known,
            two(),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            "the index does not know the domain",
            known,
            refusal(400, "code-invalid"),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            "the index does not answer",
            known,
            refusal(503, "transient"),
            StatusCode::SERVICE_UNAVAILABLE,
        ),
        (
            "the index knows no such patient",
            known,
            refusal(404, "not-found"),
            StatusCode::NO_CONTENT,
        ),
        (
            "the patient has no number the index can be asked about",
            "urn:oid:2.999.77",
            two(),
            StatusCode::NO_CONTENT,
        ),
    ] {
        let person = unrecorded(domain).ok_or("the details have items")?;
        let (facade, cdr) = holding(&person).await?;
        Mock::given(matchers::method("POST"))
            .and(matchers::path(PIX_PATH))
            .respond_with(index)
            .with_priority(1)
            .mount(&cdr)
            .await;
        Mock::given(matchers::method("DELETE"))
            .respond_with(ResponseTemplate::new(204))
            .mount(&cdr)
            .await;
        let delete = http::Request::delete(format!("/fhir/Patient/{PARTY}"))
            .body(axum::body::Body::empty())?;
        let (status, answer) = call(app(&facade), delete).await?;
        assert_eq!(expected, status, "{case}: {answer}");
        let asked = cdr.received_requests().await.unwrap_or_default();
        assert_eq!(
            expected == StatusCode::NO_CONTENT,
            asked.iter().any(|request| request.method == Method::DELETE),
            "{case}"
        );
    }
    Ok(())
}

/// The person a health record is about stays: a batch entry is refused in the words the
/// delete alone is.
#[tokio::test]
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
async fn a_batch_deletes_no_person_a_record_is_about() -> Result<(), Box<dyn Error>> {
    let (facade, cdr) = holding(&standing()).await?;
    let alone =
        http::Request::delete(format!("/fhir/Patient/{PARTY}")).body(axum::body::Body::empty())?;
    let (status, refused) = call(app(&facade), alone).await?;
    assert_eq!(StatusCode::CONFLICT, status, "{refused}");
    let bundle = json!({
        "resourceType": "Bundle",
        "type": "batch",
        "entry": [{"request": {"method": "DELETE", "url": format!("Patient/{PARTY}")}}]
    });
    let batch = with_body(Method::POST, "/fhir", &bundle, None)?;
    let (status, answer) = call(app(&facade), batch).await?;
    assert_eq!(StatusCode::OK, status, "{answer}");
    let response = &answer["entry"][0]["response"];
    assert_eq!("409 Conflict", response["status"], "{answer}");
    assert_eq!(refused["issue"], response["outcome"]["issue"], "{answer}");
    let asked = cdr.received_requests().await.unwrap_or_default();
    assert!(
        asked.iter().all(|request| request.method != Method::DELETE),
        "nobody is deleted"
    );
    Ok(())
}
