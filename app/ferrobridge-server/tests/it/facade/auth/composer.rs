// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The composer a facade write names under the bridge's own CDR credential:
//! the professional the caller's `fhirUser` names, as a `PARTY_IDENTIFIED`
//! carrying that identifier (Regulation (EU) 2025/327 Art 13(4)), or by the
//! IHE IUA health professional identifier its issuer states, a machine
//! named by its client, and a caller who names neither refused before any
//! CDR call.

use std::collections::BTreeMap;
use std::error::Error;

use ferrobridge_server::smart::SmartSettings;
use ferrohealth_smart::federation::Field;
use ferrohealth_smart::federation::Source;
use ferrohealth_smart::federation::person::AttributesSection;
use openehr_mapping_core::composition::filled::Stated;

use http::StatusCode;
use http::header;
use jsonwebtoken::Algorithm;

use super::CLIENT;
use super::Issuer;
use super::authority;
use super::bearing;
use super::ec_key;
use super::mint;
use super::secured;
use crate::facade::EHR_ID;
use crate::facade::VERSION_ONE;
use crate::facade::condition;
use crate::facade::harness;
use crate::facade::post_condition;
use crate::facade::raw;
use crate::facade::stub::mount_create;
use crate::facade::stub::mount_ehr;
use crate::facade::transaction_of;

/// The `fhirUser` of the professional's token.
const PRACTITIONER: &str = "Practitioner/pr-1";

/// Returns the composition body the last commit posted.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn posted(cdr: &wiremock::MockServer) -> Result<serde_json::Value, Box<dyn Error>> {
    let path = format!("/ehr/{EHR_ID}/composition");
    let requests = cdr.received_requests().await.unwrap_or_default();
    let commit = requests
        .iter()
        .rev()
        .find(|request| request.method.as_str() == "POST" && request.url.path() == path)
        .ok_or("the create sent a composition")?;
    Ok(serde_json::from_slice(&commit.body)?)
}

/// Returns the names under which the audit of `composition` holds what its
/// composer was filled with, and whether a reader finds a stated composer.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn filled_composer(composition: &serde_json::Value) -> (Vec<&str>, bool) {
    let named = composition["feeder_audit"]["feeder_system_audit"]["other_details"]["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| item["name"]["value"].as_str())
        .filter(|name| name.starts_with("/composer"))
        .collect();
    let stated = Stated::of(composition).value().get("composer").is_some();
    (named, stated)
}

/// Returns how many requests the stub CDR has received.
async fn calls(cdr: &wiremock::MockServer) -> usize {
    cdr.received_requests().await.unwrap_or_default().len()
}

/// Returns the composer that names `fhir_user` under `issuer`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(super) fn identified(issuer: &str, fhir_user: &str) -> serde_json::Value {
    let (kind, _) = fhir_user.split_once('/').unwrap_or_default();
    serde_json::json!({
        "_type": "PARTY_IDENTIFIED",
        "name": fhir_user,
        "identifiers": [{
            "_type": "DV_IDENTIFIER",
            "issuer": issuer,
            "id": fhir_user,
            "type": kind
        }]
    })
}

#[tokio::test]
async fn a_professional_s_write_names_them_as_the_composer() -> Result<(), Box<dyn Error>> {
    let key = ec_key("k1", Algorithm::ES256);
    let issuer = Issuer::start(&[&key]).await;
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    mount_create(&harness.cdr, VERSION_ONE, &harness.composition()).await;
    let app = secured(&harness, &authority(issuer.settings()).await);
    let mut claims = issuer.claims("user/Condition.c");
    claims["fhirUser"] = serde_json::json!(PRACTITIONER);

    let response = raw(
        app,
        bearing(post_condition(&condition()), &mint(&key, &claims)),
    )
    .await?;

    assert_eq!(StatusCode::CREATED, response.status());
    let composition = posted(&harness.cdr).await?;
    assert_eq!(
        identified(&issuer.uri(), PRACTITIONER),
        composition["composer"],
        "the composer names the professional by an identifier"
    );
    assert_eq!(
        (vec!["/composer/name", "/composer/identifiers"], false),
        filled_composer(&composition),
        "who sends a resource is no author of it"
    );
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_professional_s_iua_identifier_names_them_as_the_composer() -> Result<(), Box<dyn Error>>
{
    let key = ec_key("k1", Algorithm::ES256);
    let issuer = Issuer::start(&[&key]).await;
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    mount_create(&harness.cdr, VERSION_ONE, &harness.composition()).await;
    let mut settings = issuer.issuer_settings();
    settings.attributes = Some(AttributesSection {
        fields: BTreeMap::from([
            (
                Field::ProfessionalHpIdentifier,
                vec![Source::Claim(String::from("hp_id"))],
            ),
            (
                Field::ProfessionalIssuingAuthorityName,
                vec![Source::Constant(String::from("urn:oid:2.999.1"))],
            ),
            (
                Field::ProfessionalName,
                vec![Source::Claim(String::from("name"))],
            ),
        ]),
        ..AttributesSection::default()
    });
    let app = secured(&harness, &authority(SmartSettings::new(settings)).await);
    let mut claims = issuer.claims("user/Condition.c");
    claims["hp_id"] = serde_json::json!("hp-1");
    claims["name"] = serde_json::json!("A. Clinician");

    let response = raw(
        app,
        bearing(post_condition(&condition()), &mint(&key, &claims)),
    )
    .await?;

    assert_eq!(StatusCode::CREATED, response.status());
    let composition = posted(&harness.cdr).await?;
    assert_eq!(
        serde_json::json!({
            "_type": "PARTY_IDENTIFIED",
            "name": "A. Clinician",
            "identifiers": [{
                "_type": "DV_IDENTIFIER",
                "issuer": "urn:oid:2.999.1",
                "id": "hp-1",
                "type": "hp_identifier"
            }]
        }),
        composition["composer"],
        "the composer names the professional by their IUA identifier"
    );
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_machine_s_write_names_the_machine_as_the_composer() -> Result<(), Box<dyn Error>> {
    let key = ec_key("k1", Algorithm::ES256);
    let issuer = Issuer::start(&[&key]).await;
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    mount_create(&harness.cdr, VERSION_ONE, &harness.composition()).await;
    let app = secured(&harness, &authority(issuer.settings()).await);
    let token = mint(&key, &issuer.machine_claims("system/Condition.c"));

    let response = raw(app, bearing(post_condition(&condition()), &token)).await?;

    assert_eq!(StatusCode::CREATED, response.status());
    let composition = posted(&harness.cdr).await?;
    assert_eq!(
        serde_json::json!({
            "_type": "PARTY_IDENTIFIED",
            "name": CLIENT,
            "identifiers": [{
                "_type": "DV_IDENTIFIER",
                "issuer": issuer.uri(),
                "id": CLIENT,
                "type": "device"
            }]
        }),
        composition["composer"],
        "the composer names the machine its originating system names"
    );
    assert_eq!(
        (vec!["/composer/name", "/composer/identifiers"], false),
        filled_composer(&composition),
        "a machine that sends a resource is no author of it"
    );
    assert_eq!(
        serde_json::json!({
            "_type": "PARTY_IDENTIFIED",
            "name": "Synthetic Hospital",
            "identifiers": [{
                "_type": "DV_IDENTIFIER",
                "issuer": "urn:oid:2.999.1.1",
                "id": "synthetic-hospital",
                "type": "healthcare_provider_identifier"
            }]
        }),
        composition["context"]["health_care_facility"],
        "the facility names the health data holder the facade writes for"
    );
    assert_eq!(
        Some(CLIENT),
        composition
            .pointer("/feeder_audit/originating_system_audit/system_id")
            .and_then(serde_json::Value::as_str),
    );
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_write_whose_caller_names_no_professional_is_refused_before_the_cdr()
-> Result<(), Box<dyn Error>> {
    let key = ec_key("k1", Algorithm::ES256);
    let issuer = Issuer::start(&[&key]).await;
    for (name, claims) in [
        ("a user with no fhirUser", issuer.claims("user/Condition.c")),
        ("a Person", {
            let mut claims = issuer.claims("user/Condition.c");
            claims["fhirUser"] = serde_json::json!("Person/pe-1");
            claims
        }),
    ] {
        let harness = harness().await;
        let app = secured(&harness, &authority(issuer.settings()).await);
        let before = calls(&harness.cdr).await;

        let response = raw(
            app,
            bearing(post_condition(&condition()), &mint(&key, &claims)),
        )
        .await?;

        assert_eq!(StatusCode::FORBIDDEN, response.status(), "{name}");
        let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024).await?;
        let outcome: serde_json::Value = serde_json::from_slice(&bytes)?;
        assert_eq!("OperationOutcome", outcome["resourceType"], "{name}");
        assert_eq!("forbidden", outcome["issue"][0]["code"], "{name}");
        let diagnostics = outcome["issue"][0]["diagnostics"]
            .as_str()
            .unwrap_or_default();
        assert!(diagnostics.contains("Art 13(4)"), "{name}: {diagnostics}");
        assert_eq!(
            before,
            calls(&harness.cdr).await,
            "{name}: no CDR call was made"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_transaction_whose_caller_names_no_professional_is_refused_before_the_cdr()
-> Result<(), Box<dyn Error>> {
    let key = ec_key("k1", Algorithm::ES256);
    let issuer = Issuer::start(&[&key]).await;
    let harness = harness().await;
    let app = secured(&harness, &authority(issuer.settings()).await);
    let bundle = transaction_of(&[("urn:uuid:0000-composer", condition())]);
    let request = http::Request::post("/fhir")
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .body(axum::body::Body::from(bundle.to_string()))?;
    let token = mint(&key, &issuer.claims("user/Condition.c"));
    let before = calls(&harness.cdr).await;

    let response = raw(app, bearing(request, &token)).await?;

    assert_eq!(StatusCode::FORBIDDEN, response.status());
    assert_eq!(before, calls(&harness.cdr).await, "no CDR call was made");
    Ok(())
}
