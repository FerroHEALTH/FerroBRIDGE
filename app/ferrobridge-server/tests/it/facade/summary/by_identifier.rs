// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `Patient/$summary?identifier=[system]|[value]` (HL7 IPS 2.0.1,
//! `OperationDefinition/summary`): the patient answered by the identity
//! source over ITI-78 (`PDQm` 3.2.0 §2:3.78), over a mapping set with no
//! `Patient` context and a CDR asked for no demographics.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;
use std::sync::Arc;

use ferrobridge_server::cdr::CdrClient;
use ferrobridge_server::cdr::config::CdrConfig;
use ferrobridge_server::facade::Facade;
use ferrobridge_server::facade::programs::Programs;
use ferrobridge_server::facade::summary::Summary;
use ferrobridge_server::identity::store::MemoryStore;
use http::StatusCode;
use openehr_mapping_core::index::WebTemplateIndex;
use wiremock::Mock;
use wiremock::MockServer;
use wiremock::ResponseTemplate;
use wiremock::matchers;

use super::PATIENT_SYSTEM;
use super::UID;
use super::composition;
use super::get;
use super::guarded;
use super::linked;
use super::mount_record;
use super::mount_terminology;
use super::of_kind;
use super::packages;
use super::patient_claims;
use super::section;
use super::summary_app;
use super::summary_template;
use crate::facade::Harness;
use crate::facade::auth::Issuer;
use crate::facade::auth::bearing;
use crate::facade::auth::ec_key;
use crate::facade::auth::mint;
use crate::facade::call;
use crate::facade::handle;
use crate::facade::patient_ehr::MintsWhenNamed;
use crate::support::PSEUDONYM;
use crate::support::translator;

/// The operation on the synthetic patient's identifier.
const BY_IDENTIFIER: &str =
    "/fhir/Patient/$summary?identifier=http://example.org/fhir/sid/patients%7CSYN-PAT-2014";

/// The path of the stub identity source's ITI-78 search.
const PDQ_PATH: &str = "/pix/Patient/_search";

/// The id the identity source holds the patient under, which no document
/// carries.
const PERSON: &str = "0f5d9e2c-0000-4000-8000-000000000078";

/// Returns a harness over a stub CDR serving the patient summary with no
/// mapping context at all; `None` when the profile packages are not fetched.
async fn harness(term: &MockServer) -> Result<Option<Harness>, Box<dyn Error>> {
    let Some(packages) = packages()? else {
        return Ok(None);
    };
    let cdr = MockServer::start().await;
    let client = CdrClient::new(&CdrConfig::new(format!("{}/", cdr.uri()).parse()?))?;
    let store = Arc::new(MemoryStore::default());
    let template = summary_template()?;
    crate::conform::knows(Arc::new(WebTemplateIndex::build(&template)?));
    let summary = Summary::new(
        &template,
        Arc::new(packages),
        String::from("Synthetic operator"),
    )?;
    let facade = Arc::new(
        Facade::new(
            Programs::default(),
            handle(&store),
            client,
            linked(&cdr).await,
        )
        .with_translator(translator(term)?)
        .with_summary(Some(summary)),
    );
    Ok(Some(Harness { cdr, store, facade }))
}

/// The patient as the identity source holds it, `active` or not, with an
/// identifier of a domain this deployment does not accept.
fn registered(id: &str, active: bool) -> serde_json::Value {
    serde_json::json!({
        "resourceType": "Patient",
        "id": id,
        "meta": {"profile": ["https://profiles.ihe.net/ITI/PDQm/StructureDefinition/IHE.PDQm.Patient"]},
        "identifier": [
            {"system": PATIENT_SYSTEM, "value": "SYN-PAT-2014"},
            {"system": "http://example.org/fhir/sid/other", "value": "SYN-OTHER-1"}
        ],
        "active": active,
        "name": [{"family": "Registered", "given": ["Synthetic"]}],
        "gender": "female",
        "birthDate": "1970-01-01",
        "managingOrganization": {"reference": "Organization/registry"}
    })
}

/// Mounts `patients` as the identity source's answer to the ITI-78 search.
async fn mount_registry(server: &MockServer, patients: &[serde_json::Value]) {
    let entries: Vec<serde_json::Value> = patients
        .iter()
        .map(|patient| {
            let id = patient["id"].as_str().unwrap_or_default();
            serde_json::json!({
                "fullUrl": format!("http://registry.example/fhir/Patient/{id}"),
                "resource": patient,
                "search": {"mode": "match"}
            })
        })
        .collect();
    Mock::given(matchers::method("POST"))
        .and(matchers::path(PDQ_PATH))
        .and(matchers::body_string_contains("SYN-PAT-2014"))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(
                serde_json::json!({
                    "resourceType": "Bundle",
                    "type": "searchset",
                    "total": entries.len(),
                    "link": [{"relation": "self", "url": "http://registry.example/fhir/Patient"}],
                    "entry": entries
                })
                .to_string(),
                "application/fhir+json",
            ),
        )
        .mount(server)
        .await;
}

/// Whether `server` was asked at a path that starts with `path`.
async fn asked(server: &MockServer, path: &str) -> bool {
    server
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .any(|request| request.url.path().starts_with(path))
}

#[tokio::test]
async fn the_identity_source_names_the_patient_of_the_summary() -> Result<(), Box<dyn Error>> {
    let term = MockServer::start().await;
    let Some(harness) = harness(&term).await? else {
        return Ok(());
    };
    mount_terminology(&term).await;
    mount_record(&harness.cdr, &[composition()?]).await;
    mount_registry(
        &harness.cdr,
        &[
            registered(PERSON, true),
            registered("0f5d9e2c-0000-4000-8000-000000000079", false),
        ],
    )
    .await;
    let (status, body) = call(summary_app(&harness.facade), get(BY_IDENTIFIER)?).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(body["type"], "document");
    let patients = of_kind(&body, "Patient");
    let [patient] = patients.as_slice() else {
        return Err(format!("{} patients", patients.len()).into());
    };
    assert_eq!(patient["name"][0]["family"], "Registered", "{patient}");
    assert_eq!(patient["birthDate"], "1970-01-01");
    let held: Vec<&str> = patient["identifier"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|identifier| identifier["value"].as_str())
        .collect();
    assert_eq!(vec!["SYN-PAT-2014"], held, "the accepted domains alone");
    let medications = section(&body, "10160-0").ok_or("the medication summary")?;
    assert_eq!(1, medications["entry"].as_array().map_or(0, Vec::len));
    let text = body.to_string();
    for private in [PSEUDONYM, PERSON, "Organization/registry"] {
        assert!(!text.contains(private), "the document carries {private}");
    }
    assert!(
        !asked(&harness.cdr, "/demographic/").await,
        "the CDR is asked for no demographics"
    );
    Ok(())
}

/// Mounts an identity source that knows the patient and holds no pseudonym of
/// theirs until somebody asks for one.
async fn mount_unrecorded(server: &MockServer) {
    Mock::given(matchers::method("POST"))
        .and(matchers::path(crate::support::PIX_PATH))
        .respond_with(MintsWhenNamed)
        .with_priority(1)
        .mount(server)
        .await;
    mount_registry(server, &[registered(PERSON, true)]).await;
}

#[tokio::test]
async fn a_patient_without_a_pseudonym_has_an_empty_summary() -> Result<(), Box<dyn Error>> {
    let term = MockServer::start().await;
    let Some(harness) = harness(&term).await? else {
        return Ok(());
    };
    mount_terminology(&term).await;
    mount_unrecorded(&harness.cdr).await;
    let (status, body) = call(summary_app(&harness.facade), get(BY_IDENTIFIER)?).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(1, of_kind(&body, "Patient").len());
    assert!(
        !asked(&harness.cdr, "/ehr").await,
        "no record is looked for"
    );
    Ok(())
}

#[tokio::test]
async fn a_patient_token_does_not_reach_a_patient_without_a_pseudonym() -> Result<(), Box<dyn Error>>
{
    let term = MockServer::start().await;
    let Some(harness) = harness(&term).await? else {
        return Ok(());
    };
    mount_unrecorded(&harness.cdr).await;
    let key = ec_key("k1", jsonwebtoken::Algorithm::ES256);
    let issuer = Issuer::start(&[&key]).await;
    // An id that is no pseudonym names nobody, and nobody is not this patient.
    for launched in [PSEUDONYM, "no pseudonym"] {
        let token = mint(&key, &patient_claims(&issuer, launched));
        let (status, body) = call(
            guarded(&harness, &issuer, None).await,
            bearing(get(BY_IDENTIFIER)?, &token),
        )
        .await?;
        assert_eq!(StatusCode::NOT_FOUND, status, "{launched}: {body}");
    }
    assert!(
        !asked(&harness.cdr, PDQ_PATH).await,
        "nobody's demographics are asked for"
    );
    Ok(())
}

#[tokio::test]
async fn two_active_patients_for_one_identifier_are_no_answer() -> Result<(), Box<dyn Error>> {
    let term = MockServer::start().await;
    let Some(harness) = harness(&term).await? else {
        return Ok(());
    };
    mount_record(&harness.cdr, &[composition()?]).await;
    mount_registry(
        &harness.cdr,
        &[
            registered(PERSON, true),
            registered("0f5d9e2c-0000-4000-8000-000000000079", true),
        ],
    )
    .await;
    let (status, body) = call(summary_app(&harness.facade), get(BY_IDENTIFIER)?).await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{body}");
    Ok(())
}

#[tokio::test]
async fn an_identity_source_that_fails_is_a_503_and_no_document() -> Result<(), Box<dyn Error>> {
    let term = MockServer::start().await;
    let Some(harness) = harness(&term).await? else {
        return Ok(());
    };
    Mock::given(matchers::method("POST"))
        .and(matchers::path(PDQ_PATH))
        .respond_with(ResponseTemplate::new(503))
        .mount(&harness.cdr)
        .await;
    let (status, body) = call(summary_app(&harness.facade), get(BY_IDENTIFIER)?).await?;
    assert_eq!(StatusCode::SERVICE_UNAVAILABLE, status, "{body}");
    assert_eq!(body["issue"][0]["code"], "transient");
    Ok(())
}

#[tokio::test]
async fn an_identifier_nobody_is_known_by_answers_404() -> Result<(), Box<dyn Error>> {
    let term = MockServer::start().await;
    let Some(harness) = harness(&term).await? else {
        return Ok(());
    };
    Mock::given(matchers::method("POST"))
        .and(matchers::path(crate::support::PIX_PATH))
        .respond_with(
            ResponseTemplate::new(404).set_body_raw(
                serde_json::json!({
                    "resourceType": "OperationOutcome",
                    "issue": [{
                        "severity": "error",
                        "code": "not-found",
                        "diagnostics": "sourceIdentifier Patient Identifier not found"
                    }]
                })
                .to_string(),
                "application/fhir+json",
            ),
        )
        .with_priority(1)
        .mount(&harness.cdr)
        .await;
    let (status, body) = call(summary_app(&harness.facade), get(BY_IDENTIFIER)?).await?;
    assert_eq!(StatusCode::NOT_FOUND, status, "{body}");
    assert!(
        !asked(&harness.cdr, PDQ_PATH).await,
        "nobody's demographics are asked for"
    );
    Ok(())
}

#[tokio::test]
async fn a_patient_token_for_another_patient_learns_nothing() -> Result<(), Box<dyn Error>> {
    let term = MockServer::start().await;
    let Some(harness) = harness(&term).await? else {
        return Ok(());
    };
    mount_record(&harness.cdr, &[composition()?]).await;
    mount_registry(&harness.cdr, &[registered(PERSON, true)]).await;
    let key = ec_key("k1", jsonwebtoken::Algorithm::ES256);
    let issuer = Issuer::start(&[&key]).await;
    let token = mint(&key, &patient_claims(&issuer, "synthetic-pseudonym-2"));
    let (status, body) = call(
        guarded(&harness, &issuer, None).await,
        bearing(get(BY_IDENTIFIER)?, &token),
    )
    .await?;
    assert_eq!(StatusCode::NOT_FOUND, status, "{body}");
    assert!(
        !asked(&harness.cdr, PDQ_PATH).await,
        "nobody's demographics are asked for"
    );
    Ok(())
}

#[tokio::test]
async fn a_call_names_its_patient_once_and_in_an_accepted_domain() -> Result<(), Box<dyn Error>> {
    let term = MockServer::start().await;
    let Some(harness) = harness(&term).await? else {
        return Ok(());
    };
    for path in [
        String::from("/fhir/Patient/$summary"),
        String::from("/fhir/Patient/$summary?identifier=SYN-PAT-2014"),
        String::from("/fhir/Patient/$summary?identifier=http://example.org/other%7C1"),
        format!("{BY_IDENTIFIER}&identifier=http://example.org/fhir/sid/patients%7C2"),
        BY_IDENTIFIER.replace("Patient/$", &format!("Patient/{UID}/$")),
    ] {
        let (status, body) = call(summary_app(&harness.facade), get(&path)?).await?;
        assert_eq!(StatusCode::BAD_REQUEST, status, "{path}: {body}");
    }
    let (status, body) = call(
        summary_app(&harness.facade),
        get(&format!("/fhir/Patient/{UID}/$summary"))?,
    )
    .await?;
    assert_eq!(StatusCode::NOT_FOUND, status, "{body}");
    assert_eq!(body["issue"][0]["code"], "not-supported");
    Ok(())
}

#[tokio::test]
async fn the_statement_declares_the_operation_with_no_patient_context() -> Result<(), Box<dyn Error>>
{
    let term = MockServer::start().await;
    let Some(harness) = harness(&term).await? else {
        return Ok(());
    };
    let (status, body) = call(summary_app(&harness.facade), get("/fhir/metadata")?).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let declared = body["rest"][0]["resource"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|resource| resource["type"] == "Patient")
        .flat_map(|resource| resource["operation"].as_array().into_iter().flatten())
        .filter(|operation| operation["name"] == "summary")
        .count();
    assert_eq!(1, declared, "{body}");
    Ok(())
}
