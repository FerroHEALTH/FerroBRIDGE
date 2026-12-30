// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A site's own copy of a shipped set, over the templates a real CDR serves (#3796).

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;
use std::sync::Arc;

use axum::body::Body;
use ferrobridge_server::facade::{Facade, programs};
use ferrobridge_server::mappings::shipped::{Library, Shipped, provision::Keeper};
use ferrobridge_testkit::containers;
use http::{Request, StatusCode, header};
use serde_json::{Value, json};

use super::FHIR_JSON;
use super::shared_template::{facade_of, medicine, request_resource};
use crate::facade_e2e::{app, call};
use crate::shipped_sets::client;

/// A facade over the CDR at `base` that runs the files of the shipped set `name` as the site's own,
/// with the identity source it asks.
async fn over_a_copy(
    base: &str,
    name: &str,
) -> Result<(wiremock::MockServer, Arc<Facade>), Box<dyn Error>> {
    let shipped = Shipped::named(name).ok_or("the set is shipped")?;
    let copy = tempfile::tempdir()?;
    // The parties of `annex-x` stand in the Demographic API, which this case asks for nothing.
    for (path, text) in shipped.with_parties(false).mappings().iter() {
        let file = path.file_name().ok_or("a file name")?;
        std::fs::write(copy.path().join(file), text)?;
    }
    let sets = [programs::read_set(copy.path())?];
    let client = client(base)?;
    let keeper = Keeper::new(Library::of(&sets)?, client.clone(), true);
    keeper.settle().await?;
    assert!(
        keeper.holds().all().is_empty(),
        "the CDR takes the templates"
    );
    let templates = programs::fetch_templates(&sets, &client, None).await?;
    let compiled = programs::compile_sets(&sets, &templates)?;
    let (pix, link) = crate::support::per_identifier(&[]).await;
    Ok((pix, facade_of(compiled, client, link)))
}

/// Stores `resource` through `facade`, and returns what a read of it answers.
async fn stored(facade: &Arc<Facade>, mut resource: Value) -> Result<Value, Box<dyn Error>> {
    resource["subject"] = json!({"identifier": {
        "system": "http://example.org/fhir/sid/ferrobridge-subject",
        "value": "synthetic-subject-0001"
    }});
    let kind = resource["resourceType"].as_str().ok_or("a type")?;
    let request = Request::post(format!("/fhir/{kind}"))
        .header(header::CONTENT_TYPE, FHIR_JSON)
        .body(Body::from(resource.to_string()))?;
    let (status, created) = call(app(facade), request).await?;
    assert_eq!(StatusCode::CREATED, status, "{created}");
    let path = format!("/fhir/{kind}/{}", created["id"].as_str().ok_or("an id")?);
    read_of(facade, &path).await
}

/// Returns what `facade` answers to a read of `path`.
async fn read_of(facade: &Arc<Facade>, path: &str) -> Result<Value, Box<dyn Error>> {
    let (status, read) = call(app(facade), Request::get(path).body(Body::empty())?).await?;
    assert_eq!(StatusCode::OK, status, "{read}");
    Ok(read)
}

#[tokio::test]
async fn a_copy_of_the_prescription_set_stores_a_contained_medicine() -> Result<(), Box<dyn Error>>
{
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = containers::cdr().await?;
    let (_pix, facade) = over_a_copy(cdr.base_url(), "mpd").await?;
    let mut sent = request_resource();
    sent["contained"] = json!([medicine()]);
    sent["medicationReference"] = json!({"reference": "#synthetic-product"});
    let read = stored(&facade, sent).await?;
    let reference = &read["medicationReference"]["reference"];
    let reference = reference.as_str().ok_or("the medicine is named")?;
    let medicine = read_of(&facade, &format!("/fhir/{reference}")).await?;
    let is_there = medicine["code"].to_string().contains("N02BE01");
    assert!(is_there, "the medicine is there: {medicine}");
    Ok(())
}

#[tokio::test]
async fn a_copy_of_the_annex_x_set_loads_and_stores_a_diagnosis() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = containers::cdr().await?;
    let (_pix, facade) = over_a_copy(cdr.base_url(), "annex-x").await?;
    let code = json!({"coding": [{
        "system": "http://snomed.info/sct", "code": "38341003", "display": "Hypertensive disorder"
    }]});
    let sent = json!({
        "resourceType": "Condition",
        "meta": {"profile": ["http://hl7.eu/fhir/base/StructureDefinition/condition-eu-core"]},
        "clinicalStatus": {"coding": [{
            "system": "http://terminology.hl7.org/CodeSystem/condition-clinical", "code": "active"
        }]},
        "code": code,
        "onsetDateTime": "2026-01-12"
    });
    let read = stored(&facade, sent).await?;
    assert_eq!("38341003", read["code"]["coding"][0]["code"], "{read}");
    Ok(())
}

/// A template of the site under an identifier the server ships is the site's own: the set runs over
/// what the CDR holds.
#[test]
fn a_template_that_differs_is_told_from_the_shipped_one() -> Result<(), Box<dyn Error>> {
    let library = Library::among([
        String::from(super::shared_template::MEDICATION),
        String::from("openEHR-EHR-COMPOSITION.synthetic_of_a_site.v1.0.0"),
    ])?;
    assert_eq!(1, library.iter().count(), "one of them is shipped");
    let shipped = library.iter().next().ok_or("the shipped one")?;
    assert!(
        shipped
            .difference(shipped.source(), shipped.served())
            .is_none()
    );
    let other = Library::among([String::from(
        "openEHR-EHR-COMPOSITION.ferrobridge_ehds_record.v1.1.0",
    )])?;
    let other = other.iter().next().ok_or("the other one")?;
    assert!(shipped.difference(other.source(), other.served()).is_some());
    Ok(())
}
