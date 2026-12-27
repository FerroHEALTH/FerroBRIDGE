// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A patient whose death contradicts itself in the record: who they are is still
//! known, so what the record holds about them is found (#3250).

use std::error::Error;

use ferrobridge_server::cdr::ids::EhrId;
use ferrobridge_server::identity::PersonId;
use ferrobridge_server::identity::store::Store as _;
use http::StatusCode;
use serde_json::json;
use wiremock::Mock;
use wiremock::ResponseTemplate;
use wiremock::matchers;

use super::EHR_ID;
use super::NATIONAL_ID;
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

#[tokio::test]
async fn the_allergies_of_a_patient_whose_death_is_unclear_are_found() -> Result<(), Box<dyn Error>>
{
    let harness = annex_x().await?;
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
