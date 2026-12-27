// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A patient whose death contradicts itself in the record: who they are is still
//! known, so what the record holds about them is found (#3250).

use std::error::Error;

use axum::body::Body;
use ferrobridge_server::cdr::ids::EhrId;
use ferrobridge_server::identity::PersonId;
use ferrobridge_server::identity::store::Store as _;
use http::Request;
use http::StatusCode;
use http::header;
use serde_json::json;
use wiremock::Mock;
use wiremock::ResponseTemplate;
use wiremock::matchers;

use super::super::super::call;
use super::super::super::stub::mount_create;
use super::super::super::stub::mount_ehr;
use super::EHR_ID;
use super::Harness;
use super::NATIONAL_ID;
use super::VERSION_ONE;
use super::annex_x;
use super::composition_of;
use super::entry_row;
use super::get;
use super::groups::group_allergy_intolerance;
use super::matches;
use super::mount_rows;
use crate::facade_party_death::date;
use crate::facade_party_death::died;
use crate::facade_party_death::flag;
use crate::facade_party_meaning::PARTY;

/// Serves the person `PARTY` names, whose death contradicts itself, on the CDR of
/// `harness`, and gives them the record of the suite.
async fn serve_unclear(harness: &Harness) -> Result<(), Box<dyn Error>> {
    let mut person = died(&json!([flag(false), date("DV_DATE", "2026-12-01")]))
        .ok_or("the details have items")?;
    person["details"]["items"][0]["value"]["issuer"] = json!(NATIONAL_ID);
    Mock::given(matchers::method("GET"))
        .and(matchers::path(format!("/demographic/person/{PARTY}")))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("ETag", format!("\"{PARTY}::ferrobridge.test::1\""))
                .set_body_json(&person),
        )
        .mount(&harness.cdr)
        .await;
    let named = PersonId::new("http://example.org/fhir", crate::support::PSEUDONYM)?;
    harness
        .store
        .record_ehr(&named, &EhrId::new(EHR_ID)?)
        .await?;
    Ok(())
}

#[tokio::test]
async fn the_allergies_of_a_patient_whose_death_is_unclear_are_found() -> Result<(), Box<dyn Error>>
{
    let harness = annex_x().await?;
    serve_unclear(&harness).await?;
    let group = group_allergy_intolerance();
    let composition = composition_of(&harness, &group);
    mount_rows(&harness.cdr, &[entry_row(&composition, group.archetype)?]).await;
    let (status, body) = get(
        &harness,
        &format!("AllergyIntolerance?patient=Patient/{PARTY}"),
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(1, matches(&body).len(), "{body}");
    let (status, read) = get(&harness, &format!("Patient/{PARTY}")).await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{read}");
    Ok(())
}

/// An allergy is written about them too: only their `Patient` is not given.
#[tokio::test]
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
async fn an_allergy_of_a_patient_whose_death_is_unclear_is_stored() -> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    serve_unclear(&harness).await?;
    mount_ehr(&harness.cdr).await;
    let group = group_allergy_intolerance();
    let composition: serde_json::Value = composition_of(&harness, &group);
    mount_create(&harness.cdr, VERSION_ONE, &composition).await;
    let mut allergy = group.resource;
    allergy["meta"] = json!({ "profile": [group.profile] });
    allergy["patient"] = json!({ "reference": format!("Patient/{PARTY}") });
    let post = Request::post("/fhir/AllergyIntolerance")
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .body(Body::from(allergy.to_string()))?;
    let (status, body) = call(harness.app(), post).await?;
    assert_eq!(StatusCode::CREATED, status, "{body}");
    let written = harness
        .received("POST", &format!("/ehr/{EHR_ID}/composition"))
        .await;
    assert_eq!(1, written, "the allergy is in their record");
    Ok(())
}
