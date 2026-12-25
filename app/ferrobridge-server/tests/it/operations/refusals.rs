// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The refusals of a request the operations cannot serve.

use axum::body::Body;
use http::{Request, StatusCode, header};
use std::error::Error;

use super::FHIR_JSON;
use super::OPENEHR_JSON;
use super::PROFILE;
use super::app;
use super::bundle;
use super::call;
use super::composition;
use super::mapping_tree;

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_flat_composition_without_a_template_is_four_hundred_required()
-> Result<(), Box<dyn Error>> {
    // "`templateId` ... is also required when submitting a flat Composition to
    // `$tofhir`" (rest-api.adoc, section Query parameters).
    let root = mapping_tree()?;
    let request = serde_json::json!({
        "resourceType": "Parameters",
        "parameter": [{
            "name": "composition",
            "valueString": r#"{"diagnose/problem_diagnosis/problem_diagnosis|value":"a"}"#,
        }],
    });
    let (status, media, body) = call(
        app(&root)?,
        Request::post("/fhir/$tofhir")
            .header(header::CONTENT_TYPE, FHIR_JSON)
            .body(Body::from(request.to_string()))?,
    )
    .await?;
    assert_eq!(StatusCode::BAD_REQUEST, status, "{body}");
    assert_eq!(FHIR_JSON, media);
    let answer: serde_json::Value = serde_json::from_str(&body)?;
    assert_eq!(Some("OperationOutcome"), answer["resourceType"].as_str());
    assert_eq!(Some("required"), answer["issue"][0]["code"].as_str());
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn another_media_type_is_four_hundred_fifteen() -> Result<(), Box<dyn Error>> {
    let root = mapping_tree()?;
    for route in [
        "/fhir/$tofhir",
        "/fhir/$toopenehr",
        "/fhir/tofhir",
        "/fhir/toopenehr",
    ] {
        let (status, media, body) = call(
            app(&root)?,
            Request::post(route)
                .header(header::CONTENT_TYPE, "text/plain")
                .body(Body::from("not a FHIR body"))?,
        )
        .await?;
        assert_eq!(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            status,
            "{route} read a text/plain body"
        );
        assert_eq!(FHIR_JSON, media, "{route}");
        let answer: serde_json::Value = serde_json::from_str(&body)?;
        assert_eq!(Some("OperationOutcome"), answer["resourceType"].as_str());
    }
    Ok(())
}

#[tokio::test]
async fn an_openehr_body_on_the_enveloped_route_is_four_hundred_fifteen()
-> Result<(), Box<dyn Error>> {
    // "The `Content-Type` and `Accept` headers on the operation endpoints ...
    // refer to the FHIR envelope, not to the openEHR payload it carries"
    // (rest-api.adoc, section Media types).
    let root = mapping_tree()?;
    let (status, _, _) = call(
        app(&root)?,
        Request::post("/fhir/$tofhir")
            .header(header::CONTENT_TYPE, OPENEHR_JSON)
            .body(Body::from("{}"))?,
    )
    .await?;
    assert_eq!(StatusCode::UNSUPPORTED_MEDIA_TYPE, status);
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_body_that_is_not_a_parameters_answers_an_operation_outcome() -> Result<(), Box<dyn Error>>
{
    let root = mapping_tree()?;
    let (status, media, body) = call(
        app(&root)?,
        Request::post("/fhir/$tofhir")
            .header(header::CONTENT_TYPE, FHIR_JSON)
            .body(Body::from("not json at all"))?,
    )
    .await?;
    assert_eq!(StatusCode::BAD_REQUEST, status);
    assert_eq!(FHIR_JSON, media);
    let answer: serde_json::Value = serde_json::from_str(&body)?;
    assert_eq!(Some("OperationOutcome"), answer["resourceType"].as_str());
    assert_eq!(Some("error"), answer["issue"][0]["severity"].as_str());
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_mapping_that_cannot_run_answers_an_outcome_and_nothing_else()
-> Result<(), Box<dyn Error>> {
    // Strictness is the default: a failed mapping answers an OperationOutcome
    // and no Bundle.
    let root = mapping_tree()?;
    let mut built = composition(app(&root)?).await?;
    if let Some(object) = built.as_object_mut() {
        object.remove("uid");
    }
    let request = serde_json::json!({
        "resourceType": "Parameters",
        "parameter": [{ "name": "composition", "valueString": built.to_string() }],
    });
    let (status, _, body) = call(
        app(&root)?,
        Request::post("/fhir/$tofhir")
            .header(header::CONTENT_TYPE, FHIR_JSON)
            .body(Body::from(request.to_string()))?,
    )
    .await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{body}");
    let answer: serde_json::Value = serde_json::from_str(&body)?;
    assert_eq!(Some("OperationOutcome"), answer["resourceType"].as_str());
    assert!(
        answer["entry"].is_null() && answer["parameter"].is_null(),
        "a refusal carries no Bundle and no composition: {body}"
    );
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_bundle_with_two_subjects_is_refused_naming_them() -> Result<(), Box<dyn Error>> {
    let root = mapping_tree()?;
    let mut first: serde_json::Value =
        serde_json::from_str(ferrobridge_testkit::fixtures::R4_CONDITION_PLAIN)?;
    let mut second = first.clone();
    for (resource, subject, id) in [
        (&mut first, "Patient/one", "one"),
        (&mut second, "Patient/two", "two"),
    ] {
        if let Some(object) = resource.as_object_mut() {
            object.insert(String::from("id"), serde_json::json!(id));
            object.insert(
                String::from("meta"),
                serde_json::json!({ "profile": [PROFILE] }),
            );
            object.insert(
                String::from("subject"),
                serde_json::json!({ "reference": subject }),
            );
        }
    }
    let carried = serde_json::json!({
        "resourceType": "Bundle",
        "type": "collection",
        "entry": [{ "resource": first }, { "resource": second }],
    });
    let (status, _, body) = call(
        app(&root)?,
        Request::post("/fhir/$toopenehr")
            .header(header::CONTENT_TYPE, FHIR_JSON)
            .body(Body::from(carried.to_string()))?,
    )
    .await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{body}");
    assert!(
        body.contains("Patient/one") && body.contains("Patient/two"),
        "the outcome names the conflicting subjects: {body}"
    );
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_status_that_would_be_lost_refuses_the_run_as_it_refuses_a_write()
-> Result<(), Box<dyn Error>> {
    // FHIR R4 conformance-rules.html §2.1.0.4: a modifier "cannot be safely ignored".
    let root = mapping_tree()?;
    let mut sent: serde_json::Value = serde_json::from_str(&bundle()?)?;
    sent["entry"][0]["resource"]["verificationStatus"] = serde_json::json!({ "coding": [{
        "system": "http://terminology.hl7.org/CodeSystem/condition-ver-status",
        "code": "refuted"
    }] });
    for route in ["/fhir/$toopenehr", "/fhir/toopenehr"] {
        let (status, _, body) = call(
            app(&root)?,
            Request::post(route)
                .header(header::CONTENT_TYPE, FHIR_JSON)
                .body(Body::from(sent.to_string()))?,
        )
        .await?;
        assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{route}: {body}");
        let answer: serde_json::Value = serde_json::from_str(&body)?;
        assert_eq!(
            Some("not-supported"),
            answer["issue"][0]["code"].as_str(),
            "{route}: {body}"
        );
        assert!(
            body.contains("`refuted` of `Condition.verificationStatus`"),
            "{route}: {body}"
        );
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_detail_that_is_left_out_is_named_beside_the_composition() -> Result<(), Box<dyn Error>> {
    // rest-api.adoc, section Reporting partial results: the gaps "MUST be made
    // explicit through the OperationOutcome".
    let root = mapping_tree()?;
    let mut sent: serde_json::Value = serde_json::from_str(&bundle()?)?;
    sent["entry"][0]["resource"]["note"] = serde_json::json!([{ "text": "Seen at home" }]);
    let (status, _, body) = call(
        app(&root)?,
        Request::post("/fhir/$toopenehr")
            .header(header::CONTENT_TYPE, FHIR_JSON)
            .body(Body::from(sent.to_string()))?,
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert!(body.contains("Condition.note[0].text"), "{body}");
    Ok(())
}
