// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A prescription that a release up to 0.0.43 stored under `v1.0.0` of its template, read and
//! updated by the present set `mpd` in a real CDR, and answered by `$tofhir` (#3788).

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;
use std::sync::Arc;

use axum::body::Body;
use ferrobridge_server::cdr::template::{TemplateForm, UploadOutcome};
use ferrobridge_server::facade::{Facade, programs};
use ferrobridge_testkit::containers;
use http::{Request, StatusCode, header};
use serde_json::{Value, json};

use super::FHIR_JSON;
use super::shared_template::{
    MEDICATION, facade_over, medicine, of_type, prescription, read_back, request_resource,
};
use crate::facade_e2e::{app, call};
use crate::shipped_sets::{client, indexes_under, library};

/// The present set.
const PRESENT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/mappings/mpd"
);

/// The template releases up to 0.0.43 stored a prescription under.
const EARLIER: &str = "openEHR-EHR-COMPOSITION.ferrobridge_medication.v1.0.0";

#[tokio::test]
async fn a_prescription_of_an_earlier_release_is_read_and_updated() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = containers::cdr().await?;
    let base = cdr.base_url();
    let client = client(base)?;
    let ships = library(&["mpd"])?;
    let TemplateForm::Adl2(text) = ships.get(MEDICATION).ok_or("the template")?.form() else {
        return Err("the template is ADL 2".into());
    };
    // The present text with the earlier id: v1.1.0 only adds places.
    for text in [text.to_owned(), text.replace(MEDICATION, EARLIER)] {
        let stored = client.upload_template(TemplateForm::Adl2(&text)).await?;
        assert!(matches!(stored, UploadOutcome::Stored), "{stored:?}");
    }
    let mapping = tempfile::tempdir()?;
    for file in std::fs::read_dir(PRESENT)? {
        let file = file?;
        let text = std::fs::read_to_string(file.path())?.replace(MEDICATION, EARLIER);
        std::fs::write(mapping.path().join(file.file_name()), text)?;
    }
    let (_pix, link) = crate::support::per_identifier(&[]).await;
    let now = facade_over(base, link).await?;
    let sets = [programs::read_set(mapping.path())?];
    let templates = indexes_under(&ships, |id| id.replace(MEDICATION, EARLIER))?;
    let old = Arc::new(Facade::new(
        programs::compile_sets(&sets, &templates)?,
        now.store_handle(),
        client,
        now.settings().clone(),
    ));

    let mut sent = request_resource();
    sent["subject"] = json!({"identifier": {
        "system": "http://example.org/fhir/sid/ferrobridge-subject",
        "value": "synthetic-subject-0001"
    }});
    (sent.as_object_mut().ok_or("an object")?).remove("medicationReference");
    sent["medicationCodeableConcept"] = medicine()["code"].clone();
    let request = Request::post("/fhir/MedicationRequest")
        .header(header::CONTENT_TYPE, FHIR_JSON)
        .body(Body::from(sent.to_string()))?;
    let (status, created) = call(app(&old), request).await?;
    assert_eq!(StatusCode::CREATED, status, "{created}");
    let id = created["id"].as_str().ok_or("the id")?;
    let read = |facade: Arc<Facade>, more: &str| {
        let path = format!("/fhir/MedicationRequest/{id}{more}");
        async move { call(app(&facade), Request::get(path).body(Body::empty())?).await }
    };
    let (status, before) = read(Arc::clone(&old), "").await?;
    assert_eq!(StatusCode::OK, status, "{before}");
    for more in ["", "/_history/1"] {
        let (status, body) = read(Arc::clone(&now), more).await?;
        assert_eq!((StatusCode::OK, &before), (status, &body), "{body}");
    }

    let mut changed = before.clone();
    changed["authoredOn"] = json!("2026-10-02");
    let request = Request::put(format!("/fhir/MedicationRequest/{id}"))
        .header(header::CONTENT_TYPE, FHIR_JSON)
        .header(header::IF_MATCH, "W/\"1\"")
        .body(Body::from(changed.to_string()))?;
    let (status, updated) = call(app(&now), request).await?;
    assert_eq!(StatusCode::OK, status, "{updated}");
    let (status, after) = read(now, "").await?;
    assert_eq!(StatusCode::OK, status, "{after}");
    assert_eq!("2", after["meta"]["versionId"], "{after}");
    let stands: Value = reqwest::get(after["meta"]["source"].as_str().ok_or("a source")?)
        .await?
        .error_for_status()?
        .json()
        .await?;
    for id in [
        &stands["archetype_node_id"],
        &stands["archetype_details"]["template_id"]["value"],
    ] {
        assert_eq!(
            EARLIER, id,
            "the record stays under the version it was stored with"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_composition_of_an_earlier_release_is_given_back() -> Result<(), Box<dyn Error>> {
    let text = prescription().await?.to_string();
    let earlier = text.replace(MEDICATION, EARLIER);
    assert_ne!(text, earlier, "the composition names its template");
    let (status, answer) = read_back(&serde_json::from_str::<Value>(&earlier)?).await?;
    assert_eq!(StatusCode::OK, status, "{answer}");
    assert_eq!(1, of_type(&answer, "MedicationRequest").len(), "{answer}");
    let other = text.replace(
        MEDICATION,
        "openEHR-EHR-COMPOSITION.ferrobridge_medication.v2.0.0",
    );
    let (status, answer) = read_back(&serde_json::from_str::<Value>(&other)?).await?;
    assert!(status.is_client_error(), "{status} {answer}");
    assert!(
        answer.to_string().contains("ferrobridge_medication.v2.0.0"),
        "{answer}"
    );
    Ok(())
}

#[tokio::test]
async fn what_only_a_later_version_holds_is_named() -> Result<(), Box<dyn Error>> {
    let later = "openEHR-EHR-COMPOSITION.ferrobridge_medication.v1.2.0";
    let text = prescription().await?.to_string().replace(MEDICATION, later);
    let mut composition: Value = serde_json::from_str(&text)?;
    let items = composition.pointer_mut("/content/0/activities/0/description/items");
    let items = items.and_then(Value::as_array_mut).ok_or("the items")?;
    items.push(json!({
        "_type": "ELEMENT",
        "archetype_node_id": "at0999",
        "name": { "_type": "DV_TEXT", "value": "Synthetic addition" },
        "value": { "_type": "DV_TEXT", "value": "synthetic-value-of-a-later-version" }
    }));
    let (status, answer) = read_back(&composition).await?;
    assert_eq!(StatusCode::OK, status, "{answer}");
    let answer = answer.to_string();
    assert!(answer.contains("/items[at0999]"), "{answer}");
    assert!(!answer.contains("synthetic-value"), "{answer}");
    Ok(())
}
